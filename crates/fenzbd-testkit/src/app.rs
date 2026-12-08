//! The full fenzbd application, in-process, against mock news servers.

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use fenzbd::{App, AppHandle, Options};
use tempfile::TempDir;

use crate::client::ApiClient;

/// API key written into every generated ini.
pub const API_KEY: &str = "0123456789abcdef0123456789abcdef";
/// NZB key written into every generated ini.
pub const NZB_KEY: &str = "fedcba9876543210fedcba9876543210";

#[derive(Debug, Clone)]
struct ServerEntry {
    name: String,
    addr: SocketAddr,
    priority: u8,
    connections: u16,
    optional: bool,
}

#[derive(Debug, Clone)]
struct CategoryEntry {
    name: String,
    dir: String,
    pp: String,
    script: String,
}

/// Builder for [`TestApp`].
#[derive(Debug, Default)]
pub struct TestAppBuilder {
    servers: Vec<ServerEntry>,
    categories: Vec<CategoryEntry>,
    sorters: Vec<String>,
    scripts: Vec<(String, String)>,
    misc: Vec<(String, String)>,
}

/// A running app with its own temp home directory.
#[derive(Debug)]
pub struct TestApp {
    home: TempDir,
    app: Option<AppHandle>,
    client: ApiClient,
}

impl TestAppBuilder {
    /// Adds a news server (`priority` 0 is tried first), 2 connections.
    #[must_use]
    pub fn server(mut self, name: &str, addr: SocketAddr, priority: u8) -> Self {
        self.servers.push(ServerEntry {
            name: name.to_owned(),
            addr,
            priority,
            connections: 2,
            optional: false,
        });
        self
    }

    /// Adds a category; `dir` relative to the complete folder.
    #[must_use]
    pub fn category(mut self, name: &str, dir: &str) -> Self {
        self.categories.push(CategoryEntry {
            name: name.to_owned(),
            dir: dir.to_owned(),
            pp: String::new(),
            script: "Default".to_owned(),
        });
        self
    }

    /// Adds a category with an explicit script.
    #[must_use]
    pub fn category_with_script(mut self, name: &str, dir: &str, script: &str) -> Self {
        self.categories.push(CategoryEntry {
            name: name.to_owned(),
            dir: dir.to_owned(),
            pp: String::new(),
            script: script.to_owned(),
        });
        self
    }

    /// Adds an active TV sorter for `cats` with `sort_string` (e.g.
    /// `%sn/Season %s/%sn - S%0sE%0e.%ext`).
    #[must_use]
    pub fn tv_sorter(mut self, cats: &str, sort_string: &str) -> Self {
        let n = self.sorters.len();
        self.sorters.push(format!(
            "[[tvsorter{n}]]\nname = tvsorter{n}\norder = {n}\nmin_size = 1K\nmultipart_label = \"\"\n\
             sort_string = {sort_string}\nsort_cats = {cats},\nsort_type = 1,\nis_active = 1\n"
        ));
        self
    }

    /// Writes an (executable) script into the script folder.
    #[must_use]
    pub fn script(mut self, name: &str, content: &str) -> Self {
        self.scripts.push((name.to_owned(), content.to_owned()));
        self
    }

    /// Sets a `[misc]` option.
    #[must_use]
    pub fn misc(mut self, key: &str, value: &str) -> Self {
        self.misc.push((key.to_owned(), value.to_owned()));
        self
    }

    fn ini(&self) -> String {
        let mut s = String::from("__version__ = 19\n__encoding__ = utf-8\n[misc]\n");
        let mut misc: Vec<(String, String)> = [
            ("api_key", API_KEY),
            ("nzb_key", NZB_KEY),
            ("host", "127.0.0.1"),
            ("port", "0"),
            ("download_dir", "Downloads/incomplete"),
            ("complete_dir", "Downloads/complete"),
            ("script_dir", "scripts"),
            ("admin_dir", "admin"),
            ("log_dir", "logs"),
            ("check_new_rel", "0"),
            ("enable_https_verification", "0"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
        for (k, v) in &self.misc {
            misc.retain(|(mk, _)| mk != k);
            misc.push((k.clone(), v.clone()));
        }
        for (k, v) in misc {
            let _ = writeln!(s, "{k} = {v}");
        }
        s.push_str("[logging]\nlog_level = 2\n[servers]\n");
        for sv in &self.servers {
            let _ = write!(
                s,
                "[[{n}]]\nname = {n}\ndisplayname = {n}\nhost = 127.0.0.1\nport = {p}\n\
                 timeout = 20\nconnections = {c}\nssl = 0\nenable = 1\nrequired = 0\n\
                 optional = {o}\npriority = {pr}\nretention = 0\n",
                n = sv.name,
                p = sv.addr.port(),
                c = sv.connections,
                o = u8::from(sv.optional),
                pr = sv.priority,
            );
        }
        s.push_str("[categories]\n[[*]]\nname = *\norder = 0\npp = 3\nscript = None\ndir = \"\"\nnewzbin = \"\"\npriority = 0\n");
        for c in &self.categories {
            let _ = write!(
                s,
                "[[{n}]]\nname = {n}\norder = 1\npp = \"{pp}\"\nscript = {sc}\ndir = {d}\nnewzbin = \"\"\npriority = -100\n",
                n = c.name,
                pp = c.pp,
                sc = c.script,
                d = c.dir,
            );
        }
        s.push_str("[sorters]\n");
        for so in &self.sorters {
            s.push_str(so);
        }
        s
    }

    /// Writes the home folder and starts the app.
    ///
    /// # Errors
    /// Startup failures.
    pub async fn start(self) -> Result<TestApp> {
        let home = tempfile::Builder::new().prefix("fenzbd-e2e").tempdir()?;
        std::fs::write(home.path().join("sabnzbd.ini"), self.ini())?;
        let scripts = home.path().join("scripts");
        std::fs::create_dir_all(&scripts)?;
        for (name, content) in &self.scripts {
            let p = scripts.join(name);
            std::fs::write(&p, content)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))?;
            }
        }
        let app = launch(home.path()).await?;
        let client = client_for(&app)?;
        Ok(TestApp {
            home,
            app: Some(app),
            client,
        })
    }
}

fn options(home: &Path) -> Options {
    Options {
        config_file: Some(home.join("sabnzbd.ini")),
        no_logging_setup: std::env::var_os("FENZBD_TEST_LOG").is_none(),
        console: true,
        disable_file_log: true,
        ..Options::default()
    }
}

async fn launch(home: &Path) -> Result<AppHandle> {
    App::start(options(home)).await.context("app start")
}

fn client_for(app: &AppHandle) -> Result<ApiClient> {
    let addr = app.http_addr().context("no http listener")?;
    ApiClient::new(format!("http://{addr}"), app.api_key())
}

impl TestApp {
    /// Starts configuring an app.
    #[must_use]
    pub fn builder() -> TestAppBuilder {
        TestAppBuilder::default()
    }

    /// API client for the current instance.
    #[must_use]
    pub fn client(&self) -> &ApiClient {
        &self.client
    }

    /// The running application (`None` while stopped).
    #[must_use]
    pub fn handle(&self) -> Option<&AppHandle> {
        self.app.as_ref()
    }

    /// The home directory (holds `sabnzbd.ini`).
    #[must_use]
    pub fn home(&self) -> &Path {
        self.home.path()
    }

    /// The complete folder.
    #[must_use]
    pub fn complete_dir(&self) -> PathBuf {
        self.home.path().join("Downloads").join("complete")
    }

    /// The incomplete folder.
    #[must_use]
    pub fn incomplete_dir(&self) -> PathBuf {
        self.home.path().join("Downloads").join("incomplete")
    }

    /// The script folder.
    #[must_use]
    pub fn script_dir(&self) -> PathBuf {
        self.home.path().join("scripts")
    }

    /// Stops the app gracefully (queue persisted).
    ///
    /// # Errors
    /// Engine shutdown failures.
    pub async fn stop(&mut self) -> Result<()> {
        if let Some(app) = self.app.take() {
            app.stop().await?;
        }
        Ok(())
    }

    /// Stops (if running) and starts again on the same home directory; the client is
    /// re-pointed at the new port.
    ///
    /// # Errors
    /// Startup failures.
    pub async fn restart(&mut self) -> Result<()> {
        self.stop().await?;
        let app = launch(self.home.path()).await?;
        self.client = client_for(&app)?;
        self.app = Some(app);
        Ok(())
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        if let Some(app) = self.app.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(async move {
                let _ = app.stop().await;
            });
        }
    }
}
