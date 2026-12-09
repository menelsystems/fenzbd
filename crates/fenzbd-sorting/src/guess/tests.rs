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

// ---- release-name guesses ------------------------------------------------------------------

#[test]
fn release_name_guesses() {
    let x = g("3301.Lockdown.2016.1080p.WEB-DL.DD5.1.H264-QRTZ");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.title.as_deref(), Some("3301 Lockdown"));

    // Digit at the start, no year
    let x = g("3300.Lockdown.1080p.WEB-DL.DD5.1.H264-QRTZ");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.title.as_deref(), Some("3300 Lockdown"));

    // guessit defaults to movie; we say unknown
    let x = g("Install.msi");
    assert_eq!(x.kind, MediaKind::Unknown);
    assert_eq!(x.title.as_deref(), Some("Install msi"));

    // a three-digit number after the title is season + two-digit episode
    let x = g("31.914.hdtv-lolz");
    assert_eq!(x.kind, MediaKind::Episode);
    assert_eq!(x.title.as_deref(), Some("31"));
    assert_eq!(x.seasons, vec![9]);
    assert_eq!(x.episodes, vec![14]);

    // episode without season
    let x = g("The.Marvels.of.Newsgroups.E09.2160p-Crew");
    assert_eq!(x.kind, MediaKind::Episode);
    assert_eq!(x.seasons, vec![1]);
    assert_eq!(x.episodes, vec![9]);

    // double year
    let x = g("Star Rover 2088 2019.avi");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.title.as_deref(), Some("Star Rover 2088"));
    assert_eq!(x.year, Some(2019));

    // password in jobname
    let x = g("Tiny.Mob.s02.web.aac.x265-Grpz{{Secret}}");
    assert_eq!(x.release_group.as_deref(), Some("Grpz"));

    // part property is excluded: it stays in the title
    let x = g("Keep.Going.Part.3.2009.360i-NotME");
    assert_eq!(x.part, None);
    assert_eq!(x.title.as_deref(), Some("Keep Going Part 3"));

    let x = g("King.Charles.II.UK.S02E03.Tea.And.Cake.4320p.WEB.H265-ArGoN.mkv");
    assert_eq!(x.kind, MediaKind::Episode);
    assert_eq!(x.episode_title.as_deref(), Some("Tea And Cake"));
    assert_eq!(x.screen_size.as_deref(), Some("4320p"));
    assert_eq!(x.title.as_deref(), Some("King Charles II"));
    assert_eq!(x.country.as_deref(), Some("GB"));
    assert_eq!(x.release_group.as_deref(), Some("ArGoN"));

    let x = g("Trial Film 720p HDTV AAC x265 OURgroup-Sample");
    assert_eq!(x.release_group.as_deref(), Some("OURgroup"));
    assert_eq!(x.other, vec!["Sample"]);

    let x = g("Check Date Parsing 19.04.23");
    assert_eq!(x.date, Some(date(2019, 4, 23)));

    // anime
    let x = g("[NiceOnes] Whatever Next S4 - 37 (720p) [9F8E7D6C]");
    assert_eq!(x.seasons, vec![4]);
    assert_eq!(x.episodes, vec![37]);
    assert_eq!(x.episode_title, None);
    assert_eq!(x.title.as_deref(), Some("Whatever Next"));
    assert_eq!(x.release_group.as_deref(), Some("NiceOnes"));
}

#[test]
fn empty_name_is_an_error() {
    assert!(matches!(guess_release(""), Err(Error::EmptyName)));
}

// ---- media kind classification -------------------------------------------------------------

#[test]
fn media_kind_classification() {
    assert_eq!(
        g("KCOLB.Builders.of.Spinzone.S12.1080p.CN.WEB-DL.AAC2.0.H.264").kind,
        MediaKind::Episode
    );
    assert_eq!(
        g("The.Search.for.Green.October.1991.NORDiC.REMUX.2160p.DV.HDR.UHD-BluRay.HEVC.TrueHD.5.1-FaSTSHeeP")
            .kind,
        MediaKind::Movie
    );
    let d = g("노래자랑.1986-10-19.480p.Sun.KorSub");
    assert_eq!(d.kind, MediaKind::Episode);
    assert_eq!(d.date, Some(date(1986, 10, 19)));
    assert_eq!(d.screen_size.as_deref(), Some("480p"));
    assert_eq!(g("Script.bat").kind, MediaKind::Unknown);
    assert_eq!(
        g("Fenzbd 0.4.1 HomeBox Stereo (incl. Lua5.1).pkg").kind,
        MediaKind::Unknown
    );
}

#[test]
fn proper_detection() {
    for (name, expected) in [
        ("Unbreakable.Glass.2012.PROPER", true),
        ("Unbreakable.Glass.2012.EXTENDED.DVDRip.XviD-GoNow", false),
        ("The.Band.S02E03.The.Notes.AC3.DVDRip.XviD-ZX2200", false),
        (
            "The.Band.S02E03.The.Real.Notes.AC3.DVDRip.XviD-ZX2200",
            false,
        ),
        (
            "The.Band.S02E03.The.Notes.REAL.AC3.DVDRip.XviD-ZX2200",
            true,
        ),
        ("real.deal.2013.dvdrip.xvid.ac3-z3r0", false),
        (
            "The.Talking.Cat.S77E02.repack.ReaL.PROPER.CONVERT.1080p.WEB.h265-QQS",
            true,
        ),
        ("The.Talking.Cat.S77E02.CONVERT.1080p.WEB.h265-QQS", false),
    ] {
        assert_eq!(g(name).is_proper(), expected, "{name}");
    }
}

#[test]
fn numbers_years_and_resolutions() {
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
            "Unbreakable.Glass.2012.EXTENDED.DVDRip.XviD-GoNow",
            Some(2012),
            None,
            &[],
            &[],
        ),
        (
            "The.Band.S02E03.The.Notes.REAL.AC3.DVDRip.XviD-ZX2200",
            None,
            None,
            &[2],
            &[3],
        ),
        ("777.2001.dvdrip.xvid.ac3-z3r0", Some(2001), None, &[], &[]),
        (
            "The.Talking.Cat.S08E765.CONVERT.1080p.WEB.h265-QQS",
            None,
            Some("1080p"),
            &[8],
            &[765],
        ),
        (
            "The.Talking.Cat.1998.S77E02.repack.ReaL.PROPER.CONVERT.1080p.WEB.h265-QQS",
            Some(1998),
            Some("1080p"),
            &[77],
            &[2],
        ),
        (
            "The.Running.Glad.S04E02E03E07.1080p.WEB.h265-QQS",
            None,
            Some("1080p"),
            &[4],
            &[2, 3, 7],
        ),
        (
            "The.Running.Glad.E17.1080p.WEB.h265-QQS",
            None,
            Some("1080p"),
            &[1],
            &[17],
        ),
        (
            "The.Running.Glad.E06E09.2160p.UHD.WEB.h265-QQS",
            None,
            Some("2160p"),
            &[1],
            &[6, 9],
        ),
        (
            "The.Jogging.Hat.S12.4k.WEB.h265-QQS",
            None,
            Some("2160p"),
            &[12],
            &[],
        ),
        (
            "노래자랑.1986-10-19.480p.Sun.KorSub",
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
fn sorter_example_names() {
    let x = g("Their.Daily.Program.20290305.Big.Win.1080p.aac.hdtv-grpx.mkv");
    assert_eq!(x.date, Some(date(2029, 3, 5)));
    assert_eq!(x.title.as_deref(), Some("Their Daily Program"));
    assert_eq!(x.episode_title.as_deref(), Some("Big Win"));

    let x = g("WOW!.1988.11.30.720p.hd-tv");
    assert_eq!(x.date, Some(date(1988, 11, 30)));
    assert_eq!(x.title.as_deref(), Some("WOW!"));

    let x = g("1999 B.C. 17-03-2001 360i dvd-r.avi");
    assert_eq!(x.date, Some(date(2001, 3, 17)));
    assert_eq!(x.screen_size.as_deref(), Some("360i"));

    let x = g("Hallo_Hallo_09-OCT-1985");
    assert_eq!(x.date, Some(date(1985, 10, 9)));
    assert_eq!(x.title.as_deref(), Some("Hallo Hallo"));

    let x = g("www.example.net Hallo_Hallo_09-OCT-1985");
    assert_eq!(x.website.as_deref(), Some("www.example.net"));
    assert_eq!(x.title.as_deref(), Some("Hallo Hallo"));
    assert_eq!(x.property("nonexistent"), None);

    let x = g("wilbur.joins.the.circus.s07e55-crw.mkv");
    assert_eq!(x.title.as_deref(), Some("wilbur joins the circus"));
    assert_eq!(x.episode_title.as_deref(), Some("crw"));
    assert_eq!(x.release_group, None);

    let x = g("Baking with Marjorie S01E14 Scones 2160p DD5.1 Tea");
    assert_eq!(x.episode_title.as_deref(), Some("Scones"));
    assert_eq!(x.audio_codec.as_deref(), Some("Dolby Digital"));
    assert_eq!(x.audio_channels.as_deref(), Some("5.1"));

    let x = g("Cats.and.Dogs.S125E201.Oh.My.Word.4320p.mkv");
    assert_eq!(x.seasons, vec![125]);
    assert_eq!(x.episodes, vec![201]);

    let x = g("[www.example.com]Window.Box.Gardens.S03E14.Herb.Pots.dts.hvec-GrpLuv.mkv");
    assert_eq!(x.website.as_deref(), Some("www.example.com"));
    assert_eq!(x.title.as_deref(), Some("Window Box Gardens"));
    assert_eq!(x.episode_title.as_deref(), Some("Herb Pots"));
    assert_eq!(x.audio_codec.as_deref(), Some("DTS"));
    assert_eq!(x.release_group.as_deref(), Some("hvec-GrpLuv"));

    let x = g("Window.Box.Gardens.S03E14.DD+5.1.x265.Hi10-GrpLuv.mkv");
    assert_eq!(x.video_codec.as_deref(), Some("H.265"));
    assert_eq!(x.color_depth.as_deref(), Some("10-bit"));
    assert_eq!(x.audio_codec.as_deref(), Some("Dolby Digital Plus"));
    assert_eq!(x.release_group.as_deref(), Some("GrpLuv"));

    let x = g("Lumieres.Dansantes.1983.2160p.WEB-DL.DDP5.1.H.264-OptGrp.mkv");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.year, Some(1983));
    assert_eq!(x.release_group.as_deref(), Some("OptGrp"));
    assert_eq!(x.title.as_deref(), Some("Lumieres Dansantes"));

    let x = g("The Lucky Cat 1922 540i Tape ac3 mono-HnL proof sample.avi");
    assert_eq!(x.kind, MediaKind::Movie);
    assert_eq!(x.property("other").as_deref(), Some("Proof-Sample"));
    assert_eq!(x.release_group.as_deref(), Some("HnL"));

    let x = g("Toy_Car_Races_at_Brighton_[2015]");
    assert_eq!(x.year, Some(2015));
    assert_eq!(x.title.as_deref(), Some("Toy Car Races at Brighton"));

    let x = g("Fenzbd.rocks.2024.xvid.576p-Crew");
    assert_eq!(x.title.as_deref(), Some("Fenzbd rocks"));
    assert_eq!(x.release_group.as_deref(), Some("Crew"));
    assert_eq!(x.screen_size.as_deref(), Some("576p"));

    // no season for a plain title
    let x = g("dot's_SILLY_cafe");
    assert_eq!(x.kind, MediaKind::Unknown);
    assert!(x.seasons.is_empty());
    assert_eq!(x.title.as_deref(), Some("dot's SILLY cafe"));

    let x = g("Poppy _ (1989) _ S01E03 _ 480i.avi");
    assert_eq!(x.title.as_deref(), Some("Poppy"));
    assert_eq!(x.year, Some(1989));
}

#[test]
fn season_pack_file_names() {
    for sp in [".", "_", " "] {
        let name = format!("ep-file{sp}wxyz{sp}S31E04{sp}2160p-CrewX");
        let x = parse_release(&name, ParseOptions::default());
        assert_eq!(x.episodes, vec![4], "{name}");
        let name = format!("misc{sp}item{sp}2160p-CrewX");
        let x = parse_release(&name, ParseOptions::default());
        assert!(x.episodes.is_empty(), "{name}");
    }
}

// ---- multi-part detection (check_for_multiple input) ----------------------------------------

#[test]
fn part_indicators() {
    let o = ParseOptions { parts: true };
    for (name, cd, part) in [
        ("LEAD cd1.log", Some(1), None),
        ("LEAD CD2.log", Some(2), None),
        ("LEAD cd 3.log", Some(3), None),
        ("LEAD alpha-part2.log", None, Some(2)),
        ("LEAD part 7-omega.log", None, Some(7)),
        ("LEAD tape1.log", None, None),
        ("LEAD drive 1.log", None, None),
        ("LEAD cd4cd5cd6.cda", None, None),
        ("LEAD cd.log1", None, None),
        ("LEAD 1.log", None, None),
    ] {
        let x = parse_release(name, o);
        assert_eq!((x.cd, x.part), (cd, part), "{name}");
    }
    let x = parse_release("LEAD alpha-cd1.log", o);
    assert_eq!(x.title.as_deref(), Some("LEAD alpha"));
    let x = parse_release("LEAD cd1-omega.log", o);
    assert_eq!(x.title.as_deref(), Some("LEAD"));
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
