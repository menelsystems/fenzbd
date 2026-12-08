#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Parser behaviour tests (ported from and extending sabnzbd's `test_nzbparser.py`).

use fenzbd_nzb::{Error, MessageId, Nzb, NzbFile, ParseReport, parse_container};

fn nzb_xml(files: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
{files}
</nzb>"#
    )
}

fn file(subject: &str, segments: &str) -> String {
    format!(
        r#"<file poster="p@x" date="1700000000" subject="{subject}"><groups><group>alt.test</group></groups><segments>{segments}</segments></file>"#
    )
}

fn seg(n: u32, bytes: i64, id: &str) -> String {
    format!(r#"<segment bytes="{bytes}" number="{n}">{id}</segment>"#)
}

fn parse(s: &str) -> Nzb {
    Nzb::parse_plain(s.as_bytes(), 42).expect("parse")
}

#[test]
fn basic_document() {
    let xml = nzb_xml(&format!(
        "<head><meta type=\"title\">T</meta><meta type=\"password\">pw1</meta>\
         <meta type=\"password\">pw2</meta><meta type=\"category\">tv</meta>\
         <meta type=\"tag\">a</meta><meta type=\"tag\">b</meta><meta type=\"x-custom\">v</meta></head>{}{}",
        file(
            "&quot;a.rar&quot; yEnc (1/2)",
            &(seg(1, 100, "a1@x") + &seg(2, 50, "a2@x"))
        ),
        file("b.txt", &seg(1, 7, "b1@x")),
    ));
    let nzb = parse(&xml);
    assert_eq!(nzb.meta.title.as_deref(), Some("T"));
    assert_eq!(nzb.meta.passwords, ["pw1", "pw2"]);
    assert_eq!(nzb.meta.password(), Some("pw1"));
    assert_eq!(nzb.meta.category.as_deref(), Some("tv"));
    assert_eq!(nzb.meta.tags, ["a", "b"]);
    assert_eq!(nzb.meta.other, [("x-custom".to_owned(), "v".to_owned())]);
    assert_eq!(nzb.files.len(), 2);
    let f = &nzb.files[0];
    assert_eq!(f.poster, "p@x");
    assert_eq!(f.date, 1_700_000_000);
    assert_eq!(f.subject, "\"a.rar\" yEnc (1/2)");
    assert_eq!(f.groups, ["alt.test"]);
    assert_eq!(f.total_bytes(), 150);
    assert_eq!(f.filename(), "a.rar");
    assert_eq!(nzb.total_bytes(), 157);
    assert_eq!(nzb.segment_count(), 3);
    assert_eq!(nzb.report, ParseReport::default());
}

#[test]
fn no_namespace_no_doctype_no_declaration() {
    let xml = format!("<nzb>{}</nzb>", file("x.bin", &seg(1, 10, "id@x")));
    assert_eq!(parse(&xml).files.len(), 1);
}

#[test]
fn uppercase_tags_and_prefixed_namespace() {
    let xml = r#"<n:NZB xmlns:n="http://www.newzbin.com/DTD/2003/nzb"><n:FILE SUBJECT="s.bin" DATE="5">
        <n:GROUPS><n:GROUP>g</n:GROUP></n:GROUPS>
        <n:SEGMENTS><n:SEGMENT BYTES="3" NUMBER="1">i@x</n:SEGMENT></n:SEGMENTS></n:FILE></n:NZB>"#;
    let nzb = parse(xml);
    assert_eq!(nzb.files[0].subject, "s.bin");
    assert_eq!(nzb.files[0].date, 5);
    assert_eq!(nzb.files[0].segments[0].message_id.as_str(), "i@x");
}

#[test]
fn utf8_bom() {
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend(nzb_xml(&file("caf\u{e9}.txt", &seg(1, 5, "i@x"))).as_bytes());
    let nzb = Nzb::parse_plain(&bytes, 0).unwrap();
    assert_eq!(nzb.files[0].subject, "caf\u{e9}.txt");
}

#[test]
fn latin1_declared() {
    let xml = "<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><nzb>".to_owned()
        + &file("caf\u{e9}.txt", &seg(1, 5, "i@x"))
        + "</nzb>";
    let (bytes, _, _) = encoding_rs::WINDOWS_1252.encode(&xml);
    assert!(std::str::from_utf8(&bytes).is_err());
    let nzb = Nzb::parse_plain(&bytes, 0).unwrap();
    assert_eq!(nzb.files[0].subject, "caf\u{e9}.txt");
}

#[test]
fn undeclared_invalid_utf8_falls_back_to_windows_1252() {
    let xml = "<nzb>".to_owned() + &file("caf\u{e9}.txt", &seg(1, 5, "i@x")) + "</nzb>";
    let (bytes, _, _) = encoding_rs::WINDOWS_1252.encode(&xml);
    let nzb = Nzb::parse_plain(&bytes, 0).unwrap();
    assert_eq!(nzb.files[0].subject, "caf\u{e9}.txt");
}

#[test]
fn utf16_with_bom() {
    let xml = nzb_xml(&file("\u{4e2d}\u{6587}.txt", &seg(1, 5, "i@x")));
    let mut bytes = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        bytes.extend(u.to_le_bytes());
    }
    let nzb = Nzb::parse_plain(&bytes, 0).unwrap();
    assert_eq!(nzb.files[0].subject, "\u{4e2d}\u{6587}.txt");
}

#[test]
fn message_id_normalisation() {
    let segs = seg(1, 10, "  &lt;a@b&gt;  ")
        + &seg(2, 10, "\n   c@d\n  ")
        + &seg(3, 10, "<![CDATA[<e@f>]]>");
    let nzb = parse(&nzb_xml(&file("x.bin", &segs)));
    let ids: Vec<_> = nzb.files[0]
        .segments
        .iter()
        .map(|s| s.message_id.as_str())
        .collect();
    assert_eq!(ids, ["a@b", "c@d", "e@f"]);
    assert_eq!(nzb.files[0].segments[0].message_id.to_wire(), "<a@b>");
}

#[test]
fn escaped_brackets_in_message_id() {
    let nzb = parse(&nzb_xml(&file("x.bin", &seg(1, 10, "&lt;a@b&gt;"))));
    assert_eq!(nzb.files[0].segments[0].message_id.as_str(), "a@b");
}

#[test]
fn message_id_type() {
    assert_eq!(MessageId::new("<>"), None);
    assert_eq!(MessageId::new("  "), None);
    assert_eq!(MessageId::new("<a>").unwrap().as_str(), "a");
    assert_eq!(MessageId::new("a").unwrap().to_string(), "a");
}

#[test]
fn duplicates_first_wins_sorted_and_reported() {
    let segs = seg(3, 30, "c@x")
        + &seg(1, 10, "a@x")
        + &seg(1, 10, "a@x")
        + &seg(3, 31, "other@x")
        + &seg(2, 20, "b@x");
    let nzb = parse(&nzb_xml(&file("x.bin", &segs)));
    let f = &nzb.files[0];
    let got: Vec<_> = f
        .segments
        .iter()
        .map(|s| (s.number, s.bytes, s.message_id.as_str()))
        .collect();
    assert_eq!(got, [(1, 10, "a@x"), (2, 20, "b@x"), (3, 30, "c@x")]);
    assert_eq!(nzb.report.duplicate_segments, 1);
    assert_eq!(nzb.report.conflicting_segments, 1);
}

#[test]
fn strange_sizes_are_dropped() {
    let segs = seg(1, 0, "zero@x")
        + &seg(2, -5, "neg@x")
        + &seg(3, 8_388_608, "huge@x")
        + &seg(4, 8_388_607, "ok@x")
        + &seg(5, 1, "tiny@x");
    let nzb = parse(&nzb_xml(&file("x.bin", &segs)));
    let nums: Vec<_> = nzb.files[0].segments.iter().map(|s| s.number).collect();
    assert_eq!(nums, [4, 5]);
    assert_eq!(nzb.report.bad_segments, 3);
    assert_eq!(nzb.files[0].missing_segments(), [1, 2, 3]);
}

#[test]
fn bad_segment_attributes_are_dropped() {
    let segs = r#"<segment number="1">noBytes@x</segment>
        <segment bytes="5">noNumber@x</segment>
        <segment bytes="x" number="2">badBytes@x</segment>
        <segment bytes="5" number="-1">negNumber@x</segment>
        <segment bytes="5" number="3">   </segment>
        <segment bytes="5" number="4"/>
        <segment bytes="5" number="5">good@x</segment>"#;
    let nzb = parse(&nzb_xml(&file("x.bin", segs)));
    assert_eq!(nzb.files[0].segments.len(), 1);
    assert_eq!(nzb.report.bad_segments, 6);
}

#[test]
fn empty_files_dropped_but_others_kept() {
    let xml = nzb_xml(&(file("empty.bin", "") + &file("ok.bin", &seg(1, 5, "i@x"))));
    let nzb = parse(&xml);
    assert_eq!(nzb.files.len(), 1);
    assert_eq!(nzb.files[0].subject, "ok.bin");
    assert_eq!(nzb.report.empty_files, 1);
}

#[test]
fn only_empty_files_is_an_error() {
    let xml = nzb_xml(&file("empty.bin", ""));
    assert!(matches!(
        Nzb::parse_plain(xml.as_bytes(), 0),
        Err(Error::NoFiles)
    ));
    assert!(matches!(
        Nzb::parse_plain(b"<nzb></nzb>", 0),
        Err(Error::NoFiles)
    ));
}

#[test]
fn gaps_are_detected() {
    let segs = seg(2, 5, "b@x") + &seg(3, 5, "c@x") + &seg(6, 5, "f@x");
    let nzb = parse(&nzb_xml(&file("x.bin", &segs)));
    assert_eq!(nzb.files[0].missing_segments(), [1, 4, 5]);
    assert!(!nzb.files[0].is_contiguous());
    let ok = parse(&nzb_xml(&file(
        "x.bin",
        &(seg(1, 5, "a@x") + &seg(2, 5, "b@x")),
    )));
    assert!(ok.files[0].is_contiguous());
}

#[test]
fn entities_cdata_and_sloppy_input() {
    let xml = r#"<nzb><file poster="a &amp; b" date="1" subject="x &lt;&gt; &quot;q&quot; &apos;s&apos; &#233; &#x4e2d; &nbsp; &amp;copy;">
        <groups><group>g1</group><group> g1 </group><group>g2</group><group></group></groups>
        <segments><segment bytes="1" number="1"><![CDATA[<cd@x>]]></segment></segments></file></nzb>"#;
    let nzb = parse(xml);
    let f = &nzb.files[0];
    assert_eq!(f.poster, "a & b");
    assert_eq!(f.subject, "x <> \"q\" 's' \u{e9} \u{4e2d} &nbsp; &copy;");
    assert_eq!(f.groups, ["g1", "g2"]);
    assert_eq!(f.segments[0].message_id.as_str(), "cd@x");
}

#[test]
fn missing_subject_and_date() {
    let xml = r#"<nzb><file><segments><segment bytes="1" number="1">i@x</segment></segments></file></nzb>"#;
    let nzb = Nzb::parse_plain(xml.as_bytes(), 1234).unwrap();
    assert_eq!(nzb.files[0].subject, "");
    assert_eq!(nzb.files[0].date, 1234);
    assert_eq!(nzb.files[0].poster, "");
    assert_eq!(nzb.files[0].filename(), "unknown");
}

#[test]
fn unparsable_date_uses_default() {
    let xml = r#"<nzb><file date="yesterday" subject="s"><segments><segment bytes="1" number="1">i@x</segment></segments></file></nzb>"#;
    assert_eq!(
        Nzb::parse_plain(xml.as_bytes(), 9).unwrap().files[0].date,
        9
    );
}

#[test]
fn meta_without_type_or_text_is_ignored_and_first_title_wins() {
    let xml = r#"<nzb><head><meta>no type</meta><meta type="title"></meta>
        <meta type="Title">first</meta><meta type="title">second</meta>
        <meta type="PASSWORD">pw</meta></head>
        <file subject="s"><segments><segment bytes="1" number="1">i@x</segment></segments></file></nzb>"#;
    let nzb = parse(xml);
    assert_eq!(nzb.meta.title.as_deref(), Some("first"));
    assert_eq!(nzb.meta.passwords, ["pw"]);
    assert!(nzb.meta.other.is_empty());
}

#[test]
fn parse_is_autodetecting_for_plain() {
    let xml = nzb_xml(&file("x.bin", &seg(1, 5, "i@x")));
    let nzb = Nzb::parse(xml.as_bytes()).unwrap();
    assert_eq!(nzb.files.len(), 1);
    // `date` was given, so no wall-clock dependence
    assert_eq!(nzb.files[0].date, 1_700_000_000);
}

#[test]
fn derived_helpers() {
    let a = file("a.par2", &seg(1, 5, "a@x"));
    let b = file("b.vol000+01.par2", &seg(1, 5, "b@x"));
    let c = file("c.part01.rar", &seg(1, 5, "c@x"));
    let xml = nzb_xml(&(b + &c + &a)).replace("alt.test", "alt.one");
    let nzb = parse(&xml);
    assert_eq!(nzb.groups(), ["alt.one"]);
    assert_eq!(nzb.average_date(), Some(1_700_000_000));
    let order: Vec<_> = nzb
        .files_in_download_order()
        .iter()
        .map(|f| f.filename())
        .collect();
    assert_eq!(order, ["a.par2", "c.part01.rar", "b.vol000+01.par2"]);
    assert!(nzb.files[0].is_par2());
    assert_eq!(nzb.files[0].par2_volume().unwrap().blocks, Some(1));
    assert!(!nzb.files[1].is_par2());
    assert_eq!(nzb.md5sum.len(), 32);
    assert_eq!(nzb.md5sum, nzb.compute_md5sum());
    assert_eq!(nzb.par2_bytes(), 10);
    assert!(nzb.files[0].has_par2_in_name());
    assert!(!nzb.files[1].has_par2_in_name());
    assert_eq!(Nzb::default().average_date(), None);
}

#[test]
fn file_filename_is_sanitised() {
    let xml = nzb_xml(&file("&quot;../../etc/passwd&quot;", &seg(1, 5, "i@x")));
    let f: &NzbFile = &parse(&xml).files[0];
    assert!(!f.filename().contains('/'));
}

// ---- malformed input ----

#[test]
fn malformed_xml_is_rejected() {
    let good = nzb_xml(&file("x.bin", &seg(1, 5, "i@x")));
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", vec![]),
        ("garbage", b"this is not xml at all".to_vec()),
        ("truncated", good.as_bytes()[..good.len() / 2].to_vec()),
        (
            "truncated at end tag",
            good.trim_end()
                .trim_end_matches("</nzb>")
                .as_bytes()
                .to_vec(),
        ),
        (
            "mismatched",
            good.replace("</segments>", "</segmentz>").into_bytes(),
        ),
        (
            "duplicate attr",
            good.replace("poster=\"p@x\"", "poster=\"a\" poster=\"b\"")
                .into_bytes(),
        ),
        (
            "unquoted attr",
            good.replace("number=\"1\"", "number=1").into_bytes(),
        ),
        ("binary", vec![0, 1, 2, 3, 255, 254, 0, 60]),
    ];
    for (name, bytes) in cases {
        let r = Nzb::parse_plain(&bytes, 0);
        assert!(r.is_err(), "{name} should fail, got {r:?}");
    }
}

#[test]
fn xml_errors_carry_a_position() {
    let err = Nzb::parse_plain(b"<nzb><file></nzb>", 0).unwrap_err();
    match err {
        Error::Xml { position, .. } => assert!(position > 0),
        other => panic!("unexpected {other:?}"),
    }
    assert!(err_string(b"<a><b></a>").contains("malformed"));
}

fn err_string(b: &[u8]) -> String {
    Nzb::parse_plain(b, 0).unwrap_err().to_string()
}

#[test]
fn non_nzb_xml_has_no_files() {
    assert!(matches!(
        Nzb::parse_plain(b"<rss><channel/></rss>", 0),
        Err(Error::NoFiles)
    ));
}

#[test]
fn container_api_reports_first_error_when_nothing_parses() {
    assert!(matches!(
        parse_container(b"<oops", Some("x.nzb")),
        Err(Error::Xml { .. })
    ));
}

fn md5_hex(s: &str) -> String {
    use md5::{Digest, Md5};
    Md5::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn md5sum_matches_sabnzbd_semantics() {
    // Raw (un-normalised) text of every segment with parsable attributes, in document
    // order, including duplicates, bad sizes and files that end up empty.
    let f1 = file(
        "one.bin",
        &(seg(1, 10, "&lt;a@b&gt;")
            + &seg(1, 10, "&lt;a@b&gt;")
            + &seg(2, 0, "bad@x")
            + r#"<segment bytes="x" number="3">notcounted@x</segment>"#
            + r#"<segment number="9">nobytes@x</segment>"#
            + &seg(4, 5, " d@x ")),
    );
    let f2 = file("two.bin", &seg(1, 0, "e@x"));
    let nzb = parse(&nzb_xml(&(f1 + &f2)));
    assert_eq!(nzb.files.len(), 1);
    assert_eq!(nzb.report.empty_files, 1);
    assert_eq!(nzb.md5sum, md5_hex("<a@b><a@b>bad@x d@x e@x"));
    // kept ids are normalised, so compute_md5sum differs here
    assert_ne!(nzb.md5sum, nzb.compute_md5sum());
}

#[test]
fn duplicate_files_are_dropped() {
    let a = file("a.bin", &(seg(1, 10, "f1@x") + &seg(2, 10, "f2@x")));
    // same size, same first id, different subject -> duplicate
    let same_size = file("a2.bin", &(seg(1, 10, "f1@x") + &seg(2, 10, "other@x")));
    // same segment count, different size, same first id -> duplicate
    let same_count = file("a3.bin", &(seg(1, 11, "f1@x") + &seg(2, 11, "o2@x")));
    // different size and count, same first id -> kept
    let differs = file("a4.bin", &seg(1, 10, "f1@x"));
    // same size and count, different first id -> kept
    let other_first = file("a5.bin", &(seg(1, 10, "g1@x") + &seg(2, 10, "f2@x")));
    let nzb = parse(&nzb_xml(
        &[a, same_size, same_count, differs, other_first].concat(),
    ));
    let subjects: Vec<_> = nzb.files.iter().map(|f| f.subject.as_str()).collect();
    assert_eq!(subjects, ["a.bin", "a4.bin", "a5.bin"]);
    assert_eq!(nzb.report.duplicate_files, 2);
}

#[test]
fn filename_is_always_safe_to_join() {
    for subject in [
        "&quot;..&quot;",
        "&quot;.&quot;",
        "&quot;__ADMIN__&quot;",
        "&quot;__admin__&quot;",
        "&quot;   &quot;",
        "",
        "..",
        "&quot;a/../..&quot;",
    ] {
        let xml = nzb_xml(&file(subject, &seg(1, 5, "i@x")));
        let nzb = parse(&xml);
        let name = nzb.files[0].filename();
        assert!(
            !matches!(name, "" | "." | "..")
                && !name.contains('/')
                && !name.eq_ignore_ascii_case("__ADMIN__"),
            "subject {subject:?} gave {name:?}"
        );
    }
}

#[test]
fn lone_angle_brackets_in_message_ids() {
    let segs = seg(1, 5, "&lt;lone@x") + &seg(2, 5, "lone2@x&gt;") + &seg(3, 5, "&lt;&gt;");
    let nzb = parse(&nzb_xml(&file("x.bin", &segs)));
    let ids: Vec<_> = nzb.files[0]
        .segments
        .iter()
        .map(|s| s.message_id.as_str())
        .collect();
    assert_eq!(ids, ["lone@x", "lone2@x"]);
    assert_eq!(nzb.report.bad_segments, 1);
}
