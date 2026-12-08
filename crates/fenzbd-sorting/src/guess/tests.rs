use super::*;

fn g(name: &str) -> Guess {
    guess_release(name).expect("non-empty name")
}

fn date(y: i32, m: u8, d: u8) -> Date {
    Date {
        year: y,
        month: m,
        day: d,
    }
}

// ---- ported from tests/test_sorting.py::test_guess_what -------------------------------------

#[test]
fn sabnzbd_guess_what_cases() {
    let x = g("2147.Confinement.2015.1080p.WEB-DL.DD5.1.H264-EMRG");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.title.as_deref(), Some("2147 Confinement"));

    // Digit at the start, no year
    let x = g("2146.Confinement.1080p.WEB-DL.DD5.1.H264-EMRG");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.title.as_deref(), Some("2146 Confinement"));

    // guessit defaults to movie; we say unknown
    let x = g("Setup.exe");
    assert_eq!(x.kind, MediaKind::Unknown);
    assert_eq!(x.title.as_deref(), Some("Setup exe"));

    // bad episode info from guessit ([25, 17]): we want season 8 episode 17
    let x = g("25.817.hdtv-rofl");
    assert_eq!(x.kind, MediaKind::Episode);
    assert_eq!(x.title.as_deref(), Some("25"));
    assert_eq!(x.seasons, vec![8]);
    assert_eq!(x.episodes, vec![17]);

    // episode without season
    let x = g("The.Wonders.of.Usenet.E08.2160p-SABnzbd");
    assert_eq!(x.kind, MediaKind::Episode);
    assert_eq!(x.seasons, vec![1]);
    assert_eq!(x.episodes, vec![8]);

    // double year
    let x = g("Glade Runner 2094 2022.avi");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.title.as_deref(), Some("Glade Runner 2094"));
    assert_eq!(x.year, Some(2022));

    // password in jobname
    let x = g("Micro.Maffia.s01.web.aac.x265-Tfoe{{Wollah}}");
    assert_eq!(x.release_group.as_deref(), Some("Tfoe"));

    // part property is excluded: it stays in the title
    let x = g("No.Choking.Part.2.2008.360i-NotLOL");
    assert_eq!(x.part, None);
    assert_eq!(x.title.as_deref(), Some("No Choking Part 2"));

    let x = g("John.Hamburger.III.US.S01E01.OMG.WTF.BBQ.4320p.WEB.H265-HeliUM.mkv");
    assert_eq!(x.kind, MediaKind::Episode);
    assert_eq!(x.episode_title.as_deref(), Some("OMG WTF BBQ"));
    assert_eq!(x.screen_size.as_deref(), Some("4320p"));
    assert_eq!(x.title.as_deref(), Some("John Hamburger III"));
    assert_eq!(x.country.as_deref(), Some("US"));
    assert_eq!(x.release_group.as_deref(), Some("HeliUM"));

    let x = g("Test Movie 720p HDTV AAC x265 MYgroup-Sample");
    assert_eq!(x.release_group.as_deref(), Some("MYgroup"));
    assert_eq!(x.other, vec!["Sample"]);

    let x = g("Test Date Detection 22.07.14");
    assert_eq!(x.date, Some(date(2022, 7, 14)));

    // anime
    let x = g("[PrettyPlease] Who Cares S6 - 42 (720p) [1A2B3C4D]");
    assert_eq!(x.seasons, vec![6]);
    assert_eq!(x.episodes, vec![42]);
    assert_eq!(x.episode_title, None);
    assert_eq!(x.title.as_deref(), Some("Who Cares"));
    assert_eq!(x.release_group.as_deref(), Some("PrettyPlease"));
}

#[test]
fn empty_name_is_an_error() {
    assert!(matches!(guess_release(""), Err(Error::EmptyName)));
}

// ---- sorter type classification (test_sorter_type) ------------------------------------------

#[test]
fn sabnzbd_sorter_types() {
    assert_eq!(
        g("OGEL.NinjaGo.Masters.of.Jinspitzu.S13.1080p.CN.WEB-DL.AAC2.0.H.264").kind,
        MediaKind::Episode
    );
    assert_eq!(
        g("The.Hunt.for.Blue.November.1990.NORDiC.REMUX.2160p.DV.HDR.UHD-BluRay.HEVC.TrueHD.5.1-SLoWGoaTS")
            .kind,
        MediaKind::Movie
    );
    let d = g("가요무대.1985-11-18.480p.Sat.KorSub");
    assert_eq!(d.kind, MediaKind::Episode);
    assert_eq!(d.date, Some(date(1985, 11, 18)));
    assert_eq!(d.screen_size.as_deref(), Some("480p"));
    assert_eq!(g("Virus.cmd").kind, MediaKind::Unknown);
    assert_eq!(
        g("SABnzbd 0.3.9 LeadyNas Mono (incl. Python2.3).pkg").kind,
        MediaKind::Unknown
    );
}

#[test]
fn sabnzbd_is_proper() {
    for (name, expected) in [
        ("Undrinkable.2010.PROPER", true),
        ("Undrinkable.2010.EXTENDED.DVDRip.XviD-MoveIt", false),
        ("The.Choir.S01E02.The.Details.AC3.DVDRip.XviD-AD1100", false),
        (
            "The.Choir.S01E02.The.Real.Details.AC3.DVDRip.XviD-AD1100",
            false,
        ),
        (
            "The.Choir.S01E02.The.Details.REAL.AC3.DVDRip.XviD-AD1100",
            true,
        ),
        ("real.steal.2011.dvdrip.xvid.ac3-4lt1n", false),
        (
            "The.Stalking.Mad.S88E01.repack.ReaL.PROPER.CONVERT.1080p.WEB.h265-BTS",
            true,
        ),
        ("The.Stalking.Mad.S88E01.CONVERT.1080p.WEB.h265-BTS", false),
    ] {
        assert_eq!(g(name).is_proper(), expected, "{name}");
    }
}

#[test]
fn sabnzbd_get_values_cases() {
    // (name, year, resolution, seasons, episodes)
    type Case = (
        &'static str,
        Option<u32>,
        Option<&'static str>,
        &'static [u32],
        &'static [u32],
    );
    let cases: &[Case] = &[
        (
            "Undrinkable.2010.EXTENDED.DVDRip.XviD-MoveIt",
            Some(2010),
            None,
            &[],
            &[],
        ),
        (
            "The.Choir.S01E02.The.Details.REAL.AC3.DVDRip.XviD-AD1100",
            None,
            None,
            &[1],
            &[2],
        ),
        ("666.2000.dvdrip.xvid.ac3-4lt1n", Some(2000), None, &[], &[]),
        (
            "The.Stalking.Mad.S09E876.CONVERT.1080p.WEB.h265-BTS",
            None,
            Some("1080p"),
            &[9],
            &[876],
        ),
        (
            "The.Stalking.Mad.1999.S88E01.repack.ReaL.PROPER.CONVERT.1080p.WEB.h265-BTS",
            Some(1999),
            Some("1080p"),
            &[88],
            &[1],
        ),
        (
            "The.Walking.Sad.S03E04E05E08.1080p.WEB.h265-BTS",
            None,
            Some("1080p"),
            &[3],
            &[4, 5, 8],
        ),
        (
            "The.Walking.Sad.E16.1080p.WEB.h265-BTS",
            None,
            Some("1080p"),
            &[1],
            &[16],
        ),
        (
            "The.Walking.Sad.E05E08.2160p.UHD.WEB.h265-BTS",
            None,
            Some("2160p"),
            &[1],
            &[5, 8],
        ),
        (
            "The.Balking.Fat.S11.4k.WEB.h265-BTS",
            None,
            Some("2160p"),
            &[11],
            &[],
        ),
        (
            "가요무대.1985-11-18.480p.Sat.KorSub",
            None,
            Some("480p"),
            &[],
            &[],
        ),
    ];
    for (name, year, res, seasons, episodes) in cases {
        let x = g(name);
        assert_eq!(x.year, *year, "{name} year");
        assert_eq!(x.screen_size.as_deref(), *res, "{name} resolution");
        assert_eq!(x.seasons, *seasons, "{name} seasons");
        assert_eq!(x.episodes, *episodes, "{name} episodes");
    }
}

#[test]
fn sabnzbd_sorter_class_names() {
    let x = g("My.EveryDay.Show.20210203.Great.Success.1080p.aac.hdtv-mygrp.mkv");
    assert_eq!(x.date, Some(date(2021, 2, 3)));
    assert_eq!(x.title.as_deref(), Some("My EveryDay Show"));
    assert_eq!(x.episode_title.as_deref(), Some("Great Success"));

    let x = g("ME!.1999.12.31.720p.hd-tv");
    assert_eq!(x.date, Some(date(1999, 12, 31)));
    assert_eq!(x.title.as_deref(), Some("ME!"));

    let x = g("2000 A.D. 28-01-2000 360i dvd-r.avi");
    assert_eq!(x.date, Some(date(2000, 1, 28)));
    assert_eq!(x.screen_size.as_deref(), Some("360i"));

    let x = g("Allo_Allo_07-SEP-1984");
    assert_eq!(x.date, Some(date(1984, 9, 7)));
    assert_eq!(x.title.as_deref(), Some("Allo Allo"));

    let x = g("www.example.org Allo_Allo_07-SEP-1984");
    assert_eq!(x.website.as_deref(), Some("www.example.org"));
    assert_eq!(x.title.as_deref(), Some("Allo Allo"));
    assert_eq!(x.property("nonexistent"), None);

    let x = g("onslow.goes.to.university.s06e66-grp.mkv");
    assert_eq!(x.title.as_deref(), Some("onslow goes to university"));
    assert_eq!(x.episode_title.as_deref(), Some("grp"));
    assert_eq!(x.release_group, None);

    let x = g("Cooking with Hyacinth S01E13 Biscuits 2160p DD5.1 Cookies");
    assert_eq!(x.episode_title.as_deref(), Some("Biscuits"));
    assert_eq!(x.audio_codec.as_deref(), Some("Dolby Digital"));
    assert_eq!(x.audio_channels.as_deref(), Some("5.1"));

    let x = g("Bruce.and.Violet.S126E202.Oh.Dear.Benz.4320p.mkv");
    assert_eq!(x.seasons, vec![126]);
    assert_eq!(x.episodes, vec![202]);

    let x = g("[www.sabnzbd.org]Candle.Light.Dinners.S02E13.Elite.Soups.dts.hvec-NZBLuv.mkv");
    assert_eq!(x.website.as_deref(), Some("www.sabnzbd.org"));
    assert_eq!(x.title.as_deref(), Some("Candle Light Dinners"));
    assert_eq!(x.episode_title.as_deref(), Some("Elite Soups"));
    assert_eq!(x.audio_codec.as_deref(), Some("DTS"));
    assert_eq!(x.release_group.as_deref(), Some("hvec-NZBLuv"));

    let x = g("Candle.Light.Dinners.S02E13.DD+5.1.x265.Hi10-NZBLuv.mkv");
    assert_eq!(x.video_codec.as_deref(), Some("H.265"));
    assert_eq!(x.color_depth.as_deref(), Some("10-bit"));
    assert_eq!(x.audio_codec.as_deref(), Some("Dolby Digital Plus"));
    assert_eq!(x.release_group.as_deref(), Some("NZBLuv"));

    let x = g("Pantomimes.Lumineuses.1982.2160p.WEB-DL.DDP5.1.H.264-TheOpt.mkv");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.year, Some(1982));
    assert_eq!(x.release_group.as_deref(), Some("TheOpt"));
    assert_eq!(x.title.as_deref(), Some("Pantomimes Lumineuses"));

    let x = g("The Lucky Dog 1921 540i Tape ac3 mono-LnH proof sample.avi");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.property("other").as_deref(), Some("Proof-Sample"));
    assert_eq!(x.release_group.as_deref(), Some("LnH"));

    let x = g("Kid_Auto_Races_at_Venice_[2014]");
    assert_eq!(x.year, Some(2014));
    assert_eq!(x.title.as_deref(), Some("Kid Auto Races at Venice"));

    let x = g("SABnzbd.ftw.2023.divx.480i-Team");
    assert_eq!(x.title.as_deref(), Some("SABnzbd ftw"));
    assert_eq!(x.release_group.as_deref(), Some("Team"));
    assert_eq!(x.screen_size.as_deref(), Some("480i"));

    // no season for a plain title
    let x = g("rose's_BEAUTY_parlour");
    assert_eq!(x.kind, MediaKind::Unknown);
    assert!(x.seasons.is_empty());
    assert_eq!(x.title.as_deref(), Some("rose's BEAUTY parlour"));

    let x = g("Daisy _ (1987) _ S01E02 _ 480i.avi");
    assert_eq!(x.title.as_deref(), Some("Daisy"));
    assert_eq!(x.year, Some(1987));
}

#[test]
fn season_pack_file_names() {
    for sp in [".", "_", " "] {
        let name = format!("Yes-pack{sp}abcd{sp}S23E01{sp}2160p-SABnzbdTeam");
        let x = parse_release(&name, ParseOptions::default());
        assert_eq!(x.episodes, vec![1], "{name}");
        let name = format!("No-pack{sp}abcdefgh{sp}2160p-SABnzbdTeam");
        let x = parse_release(&name, ParseOptions::default());
        assert!(x.episodes.is_empty(), "{name}");
    }
}

// ---- multi-part detection (check_for_multiple input) ----------------------------------------

#[test]
fn part_indicators() {
    let o = ParseOptions { parts: true };
    for (name, cd, part) in [
        ("PREFIX cd1.txt", Some(1), None),
        ("PREFIX CD2.txt", Some(2), None),
        ("PREFIX cd 3.txt", Some(3), None),
        ("PREFIX foo-part2.txt", None, Some(2)),
        ("PREFIX part 7-bar.txt", None, Some(7)),
        ("PREFIX diskette1.txt", None, None),
        ("PREFIX floppy 1.txt", None, None),
        ("PREFIX cd1cd2cd3.cda", None, None),
        ("PREFIX cd.txt1", None, None),
        ("PREFIX 1.txt", None, None),
    ] {
        let x = parse_release(name, o);
        assert_eq!((x.cd, x.part), (cd, part), "{name}");
    }
    let x = parse_release("PREFIX foo-cd1.txt", o);
    assert_eq!(x.title.as_deref(), Some("PREFIX foo"));
    let x = parse_release("PREFIX cd1-bar.txt", o);
    assert_eq!(x.title.as_deref(), Some("PREFIX"));
}

// ---- scan_password ---------------------------------------------------------------------------

#[test]
fn scan_password_forms() {
    let sp = |s: &str| scan_password(s);
    assert_eq!(
        sp("Name{{secret}}"),
        ("Name".to_owned(), Some("secret".to_owned()))
    );
    assert_eq!(
        sp("Name/secret"),
        ("Name".to_owned(), Some("secret".to_owned()))
    );
    assert_eq!(
        sp("Name / secret"),
        ("Name".to_owned(), Some("secret".to_owned()))
    );
    assert_eq!(
        sp("Name password=secret"),
        ("Name".to_owned(), Some("secret".to_owned()))
    );
    assert_eq!(sp("Plain.Name"), ("Plain.Name".to_owned(), None));
    assert_eq!(sp("Name.nzb"), ("Name".to_owned(), None));
    assert_eq!(
        sp("http://example.org/some.nzb"),
        ("http://example.org/some.nzb".to_owned(), None)
    );
    assert_eq!(sp("/leading"), ("/leading".to_owned(), None));
}

// ---- date / episode formats ------------------------------------------------------------------

#[test]
fn episode_notations() {
    let x = g("Show.Name.S01E01E02.720p.HDTV.x264-GRP");
    assert_eq!((x.seasons.clone(), x.episodes), (vec![1], vec![1, 2]));
    let x = g("Show.Name.S01E01-E03.720p.HDTV.x264-GRP");
    assert_eq!(x.episodes, vec![1, 2, 3]);
    let x = g("Show.Name.S01E01-02-03.720p.HDTV.x264-GRP");
    assert_eq!(x.episodes, vec![1, 2, 3]);
    let x = g("Show.Name.1x05.HDTV.XviD-GRP");
    assert_eq!((x.seasons.clone(), x.episodes), (vec![1], vec![5]));
    let x = g("Show.Name.2x11-12.HDTV.XviD-GRP");
    assert_eq!(x.episodes, vec![11, 12]);
    let x = g("Show Name Season 3 Episode 4 720p");
    assert_eq!((x.seasons.clone(), x.episodes), (vec![3], vec![4]));
    let x = g("Show.Name.S01-S03.COMPLETE.1080p.BluRay.x264-GRP");
    assert_eq!(x.seasons, vec![1, 2, 3]);
    let x = g("Show.Name.S01.S02.720p");
    assert_eq!(x.seasons, vec![1, 2]);
}

#[test]
fn date_notations() {
    assert_eq!(
        g("Daily.Show.2024.01.31.720p.WEB.h264-GRP").date,
        Some(date(2024, 1, 31))
    );
    assert_eq!(
        g("Daily.Show.2024-01-31.720p").date,
        Some(date(2024, 1, 31))
    );
    assert_eq!(
        g("Daily Show 31.01.2024 720p").date,
        Some(date(2024, 1, 31))
    );
    assert_eq!(
        g("Daily Show 01.31.2024 720p").date,
        Some(date(2024, 1, 31))
    );
    assert_eq!(g("Daily.Show.20240131.720p").date, Some(date(2024, 1, 31)));
    assert_eq!(g("Daily Show 24-01-31").date, Some(date(2024, 1, 31)));
    // not dates
    assert_eq!(g("Movie.2019.1080p.BluRay.x264-GRP").date, None);
    assert_eq!(g("Movie.DD5.1.H.264.2160p").date, None);
}

#[test]
fn property_lookup() {
    let x = g("Show.Name.S02E03.1080p.WEB-DL.DD5.1.H.264-GRP.mkv");
    assert_eq!(x.property("season").as_deref(), Some("2"));
    assert_eq!(x.property("episode").as_deref(), Some("3"));
    assert_eq!(x.property("container").as_deref(), Some("mkv"));
    assert_eq!(x.property("source").as_deref(), Some("Web"));
    assert_eq!(x.property("type").as_deref(), Some("episode"));
    let d = g("Daily.Show.2024.01.31.720p");
    assert_eq!(d.property("date").as_deref(), Some("2024-01-31"));
}

// ---- corpus -----------------------------------------------------------------------------------

/// (name, kind, title, year, seasons, episodes, resolution, group)
type Row = (
    &'static str,
    MediaKind,
    &'static str,
    Option<u32>,
    &'static [u32],
    &'static [u32],
    Option<&'static str>,
    Option<&'static str>,
);

const E: MediaKind = MediaKind::Episode;
const M: MediaKind = MediaKind::Movie;
const U: MediaKind = MediaKind::Unknown;

#[rustfmt::skip]
const CORPUS: &[Row] = &[
    ("The.Matrix.1999.1080p.BluRay.x264-SPARKS", M, "The Matrix", Some(1999), &[], &[], Some("1080p"), Some("SPARKS")),
    ("Inception.2010.720p.BRRip.XviD.AC3-FTW", M, "Inception", Some(2010), &[], &[], Some("720p"), Some("FTW")),
    ("Blade.Runner.2049.2017.2160p.UHD.BluRay.x265-TERMINAL", M, "Blade Runner 2049", Some(2017), &[], &[], Some("2160p"), Some("TERMINAL")),
    ("Pulp Fiction (1994) 1080p BrRip x264 - YIFY", M, "Pulp Fiction", Some(1994), &[], &[], Some("1080p"), Some("YIFY")),
    ("The.Godfather.1972.REMASTERED.1080p.BluRay.H264.AAC-RARBG", M, "The Godfather", Some(1972), &[], &[], Some("1080p"), Some("RARBG")),
    ("Alien.1979.Directors.Cut.1080p.BluRay.x264-AMIABLE", M, "Alien", Some(1979), &[], &[], Some("1080p"), Some("AMIABLE")),
    ("Se7en.1995.720p.BluRay.DTS.x264-ESiR", M, "Se7en", Some(1995), &[], &[], Some("720p"), Some("ESiR")),
    ("The.French.Connection.1971.1080p.BluRay.x264-GRP", M, "The French Connection", Some(1971), &[], &[], Some("1080p"), Some("GRP")),
    ("Web.of.Lies.2012.DVDRip.XviD-GRP", M, "Web of Lies", Some(2012), &[], &[], None, Some("GRP")),
    ("Dune.2021.2160p.WEB-DL.DDP5.1.Atmos.HDR.HEVC-CMRG", M, "Dune", Some(2021), &[], &[], Some("2160p"), Some("CMRG")),
    ("Spider-Man.No.Way.Home.2021.1080p.WEBRip.x265-RARBG", M, "Spider-Man No Way Home", Some(2021), &[], &[], Some("1080p"), Some("RARBG")),
    ("Mad.Max.Fury.Road.2015.3D.1080p.BluRay.x264-GRP", M, "Mad Max Fury Road", Some(2015), &[], &[], Some("1080p"), Some("GRP")),
    ("Casablanca.1942.480p.DVDRip.x264-GRP", M, "Casablanca", Some(1942), &[], &[], Some("480p"), Some("GRP")),
    ("1917.2019.1080p.BluRay.x264-GRP", M, "1917", Some(2019), &[], &[], Some("1080p"), Some("GRP")),
    ("2012.2009.720p.BluRay.x264-GRP", M, "2012", Some(2009), &[], &[], Some("720p"), Some("GRP")),
    ("Amelie.2001.FRENCH.1080p.BluRay.x264-GRP", M, "Amelie", Some(2001), &[], &[], Some("1080p"), Some("GRP")),
    ("Movie.Title.2020.1080p.WEB.H264-GRP.mkv", M, "Movie Title", Some(2020), &[], &[], Some("1080p"), Some("GRP")),
    ("Heat.1995.UNRATED.1080p.BluRay.x264-GRP", M, "Heat", Some(1995), &[], &[], Some("1080p"), Some("GRP")),
    ("Old.Movie.1931.avi", M, "Old Movie", Some(1931), &[], &[], None, None),
    ("The.Movie.2001.1080p.10bit.BluRay.5.1.x265-GRP", M, "The Movie", Some(2001), &[], &[], Some("1080p"), Some("GRP")),
    ("Breaking.Bad.S01E01.720p.BluRay.x264-DEMAND", E, "Breaking Bad", None, &[1], &[1], Some("720p"), Some("DEMAND")),
    ("Game.of.Thrones.S08E06.The.Iron.Throne.1080p.AMZN.WEB-DL.DDP5.1.H.264-GoT", E, "Game of Thrones", None, &[8], &[6], Some("1080p"), Some("GoT")),
    ("the.office.us.s05e14.hdtv.xvid-gnarly", E, "the office us", None, &[5], &[14], None, Some("gnarly")),
    ("Friends.S10E17E18.The.Last.One.DVDRip.XviD-GRP", E, "Friends", None, &[10], &[17, 18], None, Some("GRP")),
    ("Doctor.Who.2005.S04E13.720p.HDTV.x264-FoV", E, "Doctor Who", Some(2005), &[4], &[13], Some("720p"), Some("FoV")),
    ("The.Simpsons.S33E01.1080p.WEB.h264-GOSSIP", E, "The Simpsons", None, &[33], &[1], Some("1080p"), Some("GOSSIP")),
    ("Seinfeld - 3x05 - The Parking Garage", E, "Seinfeld", None, &[3], &[5], None, None),
    ("Lost.S06E17E18.The.End.720p.BluRay.x264-REWARD", E, "Lost", None, &[6], &[17, 18], Some("720p"), Some("REWARD")),
    ("Show.Name.S01.COMPLETE.1080p.BluRay.x265-GRP", E, "Show Name", None, &[1], &[], Some("1080p"), Some("GRP")),
    ("Show.Name.S02.720p.WEB-DL.x264-GRP", E, "Show Name", None, &[2], &[], Some("720p"), Some("GRP")),
    ("Show Name S03 1080p WEB-DL DD5 1 H 264-GRP", E, "Show Name", None, &[3], &[], Some("1080p"), Some("GRP")),
    ("Anime.Title.E012.720p.WEB.x264-GRP", E, "Anime Title", None, &[1], &[12], Some("720p"), Some("GRP")),
    ("Daily.Show.2024.01.31.Guest.Name.720p.WEB.h264-GRP", E, "Daily Show", None, &[], &[], Some("720p"), Some("GRP")),
    ("The.Tonight.Show.2023-12-25.1080p.HDTV.x264-GRP", E, "The Tonight Show", None, &[], &[], Some("1080p"), Some("GRP")),
    ("Colbert.24.02.14.720p.WEB.h264", E, "Colbert", None, &[], &[], Some("720p"), None),
    ("Some.Show.14.02.2024.HDTV.x264-GRP", E, "Some Show", None, &[], &[], None, Some("GRP")),
    ("Match.of.the.Day.2024-02-10.720p.HDTV.x264-GRP", E, "Match of the Day", None, &[], &[], Some("720p"), Some("GRP")),
    ("Show.Name.Season.2.Episode.5.720p", E, "Show Name", None, &[2], &[5], Some("720p"), None),
    ("Show.Name.S01E01.mkv", E, "Show Name", None, &[1], &[1], None, None),
    ("Show_Name_S01E01_720p", E, "Show Name", None, &[1], &[1], Some("720p"), None),
    ("Show Name S01E01 720p", E, "Show Name", None, &[1], &[1], Some("720p"), None),
    ("Show.Name.s01e01.720p.hdtv.x264-grp", E, "Show Name", None, &[1], &[1], Some("720p"), Some("grp")),
    ("Show.Name.S01E100.1080p.WEB-DL.AAC2.0.H.264-GRP", E, "Show Name", None, &[1], &[100], Some("1080p"), Some("GRP")),
    ("Show.Name.E01.E02.E03.720p.HDTV", E, "Show Name", None, &[1], &[1, 2, 3], Some("720p"), None),
    ("Archer.2009.S12E08.1080p.HULU.WEB-DL.DDP5.1.H.264-NTb", E, "Archer", Some(2009), &[12], &[8], Some("1080p"), Some("NTb")),
    ("Better.Call.Saul.S06E13.Saul.Gone.1080p.NF.WEB-DL.DDP5.1.x264-NTb", E, "Better Call Saul", None, &[6], &[13], Some("1080p"), Some("NTb")),
    ("Ted.Lasso.S03E12.So.Long.Farewell.2160p.ATVP.WEB-DL.DDP5.1.Atmos.DV.HEVC-NTb", E, "Ted Lasso", None, &[3], &[12], Some("2160p"), Some("NTb")),
    ("The.Mandalorian.S03E08.Chapter.24.The.Return.1080p.DSNP.WEB-DL.DDP5.1.Atmos.H.264-FLUX", E, "The Mandalorian", None, &[3], &[8], Some("1080p"), Some("FLUX")),
    ("Severance.S02E01.Hello.Ms.Cobel.2160p.ATVP.WEB-DL.DDP5.1.Atmos.DV.H.265-FLUX", E, "Severance", None, &[2], &[1], Some("2160p"), Some("FLUX")),
    ("Shogun.2024.S01E10.A.Dream.of.a.Dream.1080p.DSNP.WEB-DL.DDP5.1.H.264-NTb", E, "Shogun", Some(2024), &[1], &[10], Some("1080p"), Some("NTb")),
    ("Show.Name.S01E01.PROPER.720p.HDTV.x264-GRP", E, "Show Name", None, &[1], &[1], Some("720p"), Some("GRP")),
    ("Show.Name.S01E01.REPACK.1080p.WEB.H264-GRP", E, "Show Name", None, &[1], &[1], Some("1080p"), Some("GRP")),
    ("Show.Name.US.S01E01.720p.HDTV.x264-GRP", E, "Show Name", None, &[1], &[1], Some("720p"), Some("GRP")),
    ("Show.Name.UK.S01E01.720p.HDTV.x264-GRP", E, "Show Name", None, &[1], &[1], Some("720p"), Some("GRP")),
    ("Show.Name.2014.S01E01.720p.HDTV.x264-GRP", E, "Show Name", Some(2014), &[1], &[1], Some("720p"), Some("GRP")),
    ("Show.Name.S01E01.1080i.HDTV.MPEG2-GRP", E, "Show Name", None, &[1], &[1], Some("1080i"), Some("GRP")),
    ("Show.Name.S01E01.576p.PDTV.x264-GRP", E, "Show Name", None, &[1], &[1], Some("576p"), Some("GRP")),
    ("Show.Name.S01E01.DVDRip.XviD-GRP", E, "Show Name", None, &[1], &[1], None, Some("GRP")),
    ("Show.Name.S01E01.1920x1080.HDTV", E, "Show Name", None, &[1], &[1], Some("1080p"), None),
    ("[SubGroup] Anime Show - 05 [720p] [ABCD1234].mkv", E, "Anime Show", None, &[1], &[5], Some("720p"), Some("SubGroup")),
    ("[Group] Some Show S2 - 11 (1080p) [ABCDEF12]", E, "Some Show", None, &[2], &[11], Some("1080p"), Some("Group")),
    ("Mini.Series.S01E01.Part.One.720p.HDTV.x264-GRP", E, "Mini Series", None, &[1], &[1], Some("720p"), Some("GRP")),
    ("Setup.exe", U, "Setup exe", None, &[], &[], None, None),
    ("Virus.cmd", U, "Virus cmd", None, &[], &[], None, None),
    ("ubuntu-22.04.3-desktop-amd64.iso", U, "ubuntu-22 04 3-desktop-amd64", None, &[], &[], None, None),
    ("Some Random Download", U, "Some Random Download", None, &[], &[], None, None),
    ("Photos_Holiday_Archive", U, "Photos Holiday Archive", None, &[], &[], None, None),
    ("Debian 12 netinst", U, "Debian 12 netinst", None, &[], &[], None, None),
    ("My.Linux.Distro.x86_64", U, "My Linux Distro x86 64", None, &[], &[], None, None),
    ("album.name-2019-FLAC-GRP", M, "album name", Some(2019), &[], &[], None, Some("GRP")),
    ("Dir.Name.2020.1080p.WEB.H264-GRP{{password}}", M, "Dir Name", Some(2020), &[], &[], Some("1080p"), Some("GRP")),
    ("Movie.Name.2020.1080p.WEB.H264-GRP / secret", M, "Movie Name", Some(2020), &[], &[], Some("1080p"), Some("GRP")),
    ("Movie.Name.2020.1080p.WEB.H264-GRP.nzb", M, "Movie Name", Some(2020), &[], &[], Some("1080p"), Some("GRP")),
    ("Movie Name (2020) [1080p]", M, "Movie Name", Some(2020), &[], &[], Some("1080p"), None),
    ("Movie.Name.[2020].720p.x264", M, "Movie Name", Some(2020), &[], &[], Some("720p"), None),
    ("Movie_Name_2020_720p_x264-GRP", M, "Movie Name", Some(2020), &[], &[], Some("720p"), Some("GRP")),
    ("Some.Movie.2008.1080p.BluRay.DTS-HD.MA.5.1.x264-GRP", M, "Some Movie", Some(2008), &[], &[], Some("1080p"), Some("GRP")),
    ("Some.Movie.2008.1080p.BluRay.TrueHD.7.1.x264-GRP", M, "Some Movie", Some(2008), &[], &[], Some("1080p"), Some("GRP")),
    ("Some.Movie.2008.HDRip.XviD.MP3-GRP", M, "Some Movie", Some(2008), &[], &[], None, Some("GRP")),
    ("Some.Movie.2008.720p.HD-DVD.x264-GRP", M, "Some Movie", Some(2008), &[], &[], Some("720p"), Some("GRP")),
    ("Some.Movie.2008.BDRip.x264.AC3-GRP", M, "Some Movie", Some(2008), &[], &[], None, Some("GRP")),
    ("Some.Movie.2008.WEBRip.x264.AAC-GRP", M, "Some Movie", Some(2008), &[], &[], None, Some("GRP")),
    ("Some.Movie.2008.AV1.Opus.1080p-GRP", M, "Some Movie", Some(2008), &[], &[], Some("1080p"), Some("GRP")),
    ("Interstellar.2014.IMAX.2160p.BluRay.x265.10bit.HDR.DTS-HD.MA.5.1-GRP", M, "Interstellar", Some(2014), &[], &[], Some("2160p"), Some("GRP")),
    ("The.Real.World.S01E01.720p.HDTV.x264-GRP", E, "The Real World", None, &[1], &[1], Some("720p"), Some("GRP")),
    ("Proper.Manors.S01E01.720p.HDTV.x264-GRP", E, "Proper Manors", None, &[1], &[1], Some("720p"), Some("GRP")),
    ("Sample.Show.S01E01.720p.HDTV.x264-GRP", E, "Sample Show", None, &[1], &[1], Some("720p"), Some("GRP")),
    ("Dvd.Collector.2012.720p.BluRay.x264-GRP", M, "Dvd Collector", Some(2012), &[], &[], Some("720p"), Some("GRP")),
    ("Tape.Worm.2012.720p.BluRay.x264-GRP", M, "Tape Worm", Some(2012), &[], &[], Some("720p"), Some("GRP")),
    ("Show.Name.S01E01.Episode.Title.Here.720p.HDTV.x264-GRP", E, "Show Name", None, &[1], &[1], Some("720p"), Some("GRP")),
    ("Show.Name.S01E01.Episode.Title.Here", E, "Show Name", None, &[1], &[1], None, None),
    ("Wilfred.US.S02E01.720p.HDTV.x264-GRP", E, "Wilfred", None, &[2], &[1], Some("720p"), Some("GRP")),
    ("Top.Gear.S29E01.1080p.HDTV.H264-GRP", E, "Top Gear", None, &[29], &[1], Some("1080p"), Some("GRP")),
    ("Show.Name.S01E01.HDTV.x264.AAC.mp4", E, "Show Name", None, &[1], &[1], None, None),
    ("Show.Name.S01E01.WEB.x264-GRP.avi", E, "Show Name", None, &[1], &[1], None, Some("GRP")),
    ("Kids.Show.S01E01.480p.DVD.x264-GRP", E, "Kids Show", None, &[1], &[1], Some("480p"), Some("GRP")),
    ("Documentary.2020.1080p.WEB-DL.AAC2.0.H.264", M, "Documentary", Some(2020), &[], &[], Some("1080p"), None),
    ("Concert.Live.2019.1080i.HDTV.AC3.MPEG2-GRP", M, "Concert Live", Some(2019), &[], &[], Some("1080i"), Some("GRP")),
    ("Foreign.Film.2005.GERMAN.DVDRip.XviD-GRP", M, "Foreign Film", Some(2005), &[], &[], None, Some("GRP")),
    ("Long.Title.With.Many.Words.Before.The.Year.1987.720p", M, "Long Title With Many Words Before The Year", Some(1987), &[], &[], Some("720p"), None),
];

#[test]
fn corpus() {
    let mut failures = Vec::new();
    for (name, kind, title, year, seasons, episodes, res, group) in CORPUS {
        let x = g(name);
        let mut bad = Vec::new();
        if x.kind != *kind {
            bad.push(format!("kind {:?} != {:?}", x.kind, kind));
        }
        if x.title.as_deref() != Some(*title) {
            bad.push(format!("title {:?} != {:?}", x.title, title));
        }
        if x.year != *year {
            bad.push(format!("year {:?} != {:?}", x.year, year));
        }
        if x.seasons != *seasons && !(seasons.is_empty() && x.kind != E) {
            bad.push(format!("seasons {:?} != {:?}", x.seasons, seasons));
        }
        if x.episodes != *episodes {
            bad.push(format!("episodes {:?} != {:?}", x.episodes, episodes));
        }
        if x.screen_size.as_deref() != *res {
            bad.push(format!("res {:?} != {:?}", x.screen_size, res));
        }
        if x.release_group.as_deref() != *group {
            bad.push(format!("group {:?} != {:?}", x.release_group, group));
        }
        if !bad.is_empty() {
            failures.push(format!("{name}: {}", bad.join("; ")));
        }
    }
    assert!(
        failures.is_empty(),
        "{} corpus failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn corpus_is_large_enough() {
    assert!(CORPUS.len() >= 100, "{}", CORPUS.len());
}

#[test]
fn parenthesised_country_and_year() {
    let x = g("The Office (US) S02E03 720p HDTV x264-GRP");
    assert_eq!(x.title.as_deref(), Some("The Office"));
    assert_eq!(x.country.as_deref(), Some("US"));
    assert_eq!(x.seasons, vec![2]);
    let x = g("Show.Name.(UK).S01E01.720p");
    assert_eq!(x.title.as_deref(), Some("Show Name"));
    assert_eq!(x.country.as_deref(), Some("GB"));
    let x = g("Show Name (2019) S01E01 720p");
    assert_eq!(x.title.as_deref(), Some("Show Name"));
    assert_eq!(x.year, Some(2019));
    let x = g("Show Name (US) (2019) S01E01 720p");
    assert_eq!(x.title.as_deref(), Some("Show Name"));
    assert_eq!((x.country.as_deref(), x.year), (Some("US"), Some(2019)));
    // not a country code
    assert_eq!(g("Show Name (XX) S01E01").country, None);
}

#[test]
fn trailing_tags_are_not_part_of_the_group() {
    let x = g("Show.S01E01.720p.HDTV.x264-GRP[rarbg]");
    assert_eq!(x.release_group.as_deref(), Some("GRP"));
    let x = g("Movie.2020.1080p.WEB.H264-GRP[eztv.re]");
    assert_eq!(x.release_group.as_deref(), Some("GRP"));
}

#[test]
fn anime_resolution_is_not_an_episode() {
    let x = g("[Group] Show Name - 1080 [ABCD1234]");
    assert!(x.episodes.is_empty());
    assert_eq!(x.screen_size.as_deref(), Some("1080p"));
    let x = g("[Group] Show Name - 720 [ABCD1234].mkv");
    assert!(x.episodes.is_empty());
    assert_eq!(x.screen_size.as_deref(), Some("720p"));
    let x = g("[Group] Show Name - 05v2 (BD 1080p HEVC) [ABCD1234]");
    assert_eq!(x.episodes, vec![5]);
    assert_eq!(x.episode_title, None);
    assert_eq!(x.screen_size.as_deref(), Some("1080p"));
    assert_eq!(x.title.as_deref(), Some("Show Name"));
}

#[test]
fn season_only_has_no_episode_title() {
    let x = g("Show.Name.S01.COMPLETE.1080p.BluRay.x265-GRP");
    assert_eq!(x.episode_title, None);
    let x = g("Show.Name.S01.Extras.720p");
    assert_eq!(x.episode_title, None);
}

#[test]
fn four_digit_season() {
    let x = g("Show.Name.S2024E01.720p.HDTV.x264-GRP");
    assert_eq!((x.seasons, x.episodes), (vec![2024], vec![1]));
}
