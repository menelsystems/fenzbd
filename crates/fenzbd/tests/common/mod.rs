//! Shared end-to-end scenario: multi-server download with missing articles → par2 repair →
//! unpack → sort → user script → history.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, unreachable_pub)]

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::Duration;

use fenzbd_nntp::mock::MockServer;
use fenzbd_testkit::{Packing, Release, TestApp};
use serde_json::Value;

pub const SHOW: &str = "Show.Name.S01E02.720p.WEB.x264-GRP";
pub const SORT_STRING: &str = "%sn/Season %s/%sn - S%0sE%0e.%ext";
pub const TIMEOUT: Duration = Duration::from_secs(90);

/// Shell script that dumps its `SAB_*` environment next to the job's files.
pub const ENV_SCRIPT: &str = "#!/bin/sh\nenv | grep '^SAB_' > \"$SAB_COMPLETE_DIR/sab_env.txt\"\necho \"env dumped\"\nexit 0\n";

/// A release of the show with an episode file and an nfo, packed as asked, 25% par2 (the engine estimates ~3 lost blocks per missing article, like sabnzbd).
pub fn show_release(packing: Packing, seed: u64) -> Release {
    Release::builder(SHOW)
        .file("show.name.s01e02.720p.web.x264-grp.mkv", 2_400_000)
        .file("show.name.s01e02.nfo", 3_000)
        .packing(packing)
        .par2(25)
        .article_size(32 * 1024)
        .seed(seed)
        .build()
        .unwrap()
}

/// Article split: `primary` lacks 5% (present on the backup) plus `both`; the backup lacks
/// a different set plus `both`. `both` needs par2.
pub struct Missing {
    pub primary: HashSet<String>,
    pub backup: HashSet<String>,
    pub both: HashSet<String>,
}

pub fn plan_missing(release: &Release, both_count: usize) -> Missing {
    let data = release.data_article_ids();
    let five_pct = (data.len() / 20).max(2);
    let both = Release::pick(&data, both_count, 7, &HashSet::new());
    let primary_only = Release::pick(&data, five_pct, 11, &both);
    let mut exclude: HashSet<String> = both.union(&primary_only).cloned().collect();
    exclude.extend(data.iter().take(2).cloned());
    let backup_only = Release::pick(&data, five_pct, 13, &exclude);
    Missing {
        primary: primary_only.union(&both).cloned().collect(),
        backup: backup_only.union(&both).cloned().collect(),
        both,
    }
}

pub struct Servers {
    pub primary: MockServer,
    pub backup: MockServer,
    pub missing: Missing,
}

pub async fn servers(release: &Release, both_count: usize) -> Servers {
    let missing = plan_missing(release, both_count);
    assert!(missing.both.len() <= release.recovery_blocks());
    Servers {
        primary: release.mock_server(&missing.primary).await,
        backup: release.mock_server(&missing.backup).await,
        missing,
    }
}

pub async fn app(servers: &Servers) -> TestApp {
    TestApp::builder()
        .server("primary", servers.primary.addr(), 0)
        .server("backup", servers.backup.addr(), 1)
        .category("tv", "tv")
        .tv_sorter("tv", SORT_STRING)
        .script("env.sh", ENV_SCRIPT)
        .start()
        .await
        .unwrap()
}

pub fn stage_lines(slot: &Value, stage: &str) -> Vec<String> {
    slot["stage_log"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["name"] == stage)
        .flat_map(|s| s["actions"].as_array().cloned().unwrap_or_default())
        .filter_map(|a| a.as_str().map(str::to_owned))
        .collect()
}

pub fn read_env(path: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("script env file {}: {e}", path.display()))
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

/// The full pipeline for one packing.
pub async fn full_pipeline(packing: Packing, seed: u64) {
    let release = show_release(packing, seed);
    let servers = servers(&release, 3).await;
    let app = app(&servers).await;
    let client = app.client();

    let id = client
        .add_nzb(
            &release.nzb_filename(),
            release.nzb().into_bytes(),
            &[("cat", "tv"), ("script", "env.sh"), ("priority", "1")],
        )
        .await
        .unwrap();
    let slot = client.wait_finished(&id, TIMEOUT).await.unwrap();
    assert_eq!(slot["status"], "Completed", "history slot: {slot:#}");

    // Sorted into complete/tv/Show Name/Season 1/.
    let season = app
        .complete_dir()
        .join("tv")
        .join("Show Name")
        .join("Season 1");
    assert_eq!(
        Path::new(slot["storage"].as_str().unwrap()),
        season,
        "storage in {slot:#}"
    );
    let episode = season.join("Show Name - S01E02.mkv");
    let data = std::fs::read(&episode)
        .unwrap_or_else(|e| panic!("{}: {e}; folder: {:?}", episode.display(), ls(&season)));
    assert!(data == release.payload[0].1, "episode content differs");

    // Repaired with par2, unpacked (unless posted plain).
    let repair = stage_lines(&slot, "Repair");
    assert!(!repair.is_empty(), "no Repair stage in {slot:#}");
    if packing != Packing::None {
        assert!(
            !stage_lines(&slot, "Unpack").is_empty(),
            "no Unpack stage in {slot:#}"
        );
        // pp=3 removes the archives.
        assert!(
            !ls(&season)
                .iter()
                .any(|n| n.ends_with(".rar") || n.ends_with(".7z") || n.ends_with(".zip")),
            "archives left: {:?}",
            ls(&season)
        );
    }

    // Both servers served articles.
    assert!(servers.primary.stats().count("BODY") > 0);
    assert!(servers.backup.stats().count("BODY") > 0);

    // The script ran with sabnzbd's environment.
    let env = read_env(&season.join("sab_env.txt"));
    assert_eq!(
        env.get("SAB_CAT").map(String::as_str),
        Some("tv"),
        "{env:?}"
    );
    assert_eq!(
        env.get("SAB_COMPLETE_DIR").map(Path::new),
        Some(season.as_path()),
        "{env:?}"
    );
    assert_eq!(
        env.get("SAB_PP_STATUS").map(String::as_str),
        Some("0"),
        "{env:?}"
    );
    assert_eq!(
        env.get("SAB_FINAL_NAME").map(String::as_str),
        Some(SHOW),
        "{env:?}"
    );
    assert_eq!(
        env.get("SAB_FILENAME"),
        Some(&release.nzb_filename()),
        "{env:?}"
    );
    assert_eq!(env.get("SAB_PP").map(String::as_str), Some("3"), "{env:?}");
    assert_eq!(
        env.get("SAB_PRIORITY").map(String::as_str),
        Some("1"),
        "{env:?}"
    );
    assert!(env.contains_key("SAB_NZO_ID"), "{env:?}");
    assert_eq!(slot["script"], "env.sh");
}

pub fn ls(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}
