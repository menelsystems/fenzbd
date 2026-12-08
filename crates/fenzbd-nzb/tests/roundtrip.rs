#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Writer tests and the parse(to_xml(x)) == x property.

use fenzbd_nzb::{MessageId, Meta, Nzb, NzbFile, ParseReport, Segment};
use proptest::prelude::*;

/// Text without XML-illegal control characters but with plenty of markup-hostile ones.
fn text() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            8 => proptest::char::range(' ', '~'),
            1 => Just('\n'),
            1 => Just('\t'),
            1 => Just('\r'),
            2 => proptest::char::range('\u{a0}', '\u{2fff}'),
            1 => Just('\u{1f600}'),
            1 => Just('<'),
            1 => Just('&'),
            1 => Just('"'),
            1 => Just('\''),
            1 => Just(']'),
        ],
        0..30,
    )
    .prop_map(|v| v.into_iter().collect())
}

fn non_empty_text() -> impl Strategy<Value = String> {
    text().prop_filter("non-empty", |s| !s.is_empty())
}

fn group_name() -> impl Strategy<Value = String> {
    "[a-z]{1,8}(\\.[a-z]{1,8}){0,3}"
}

fn message_id() -> impl Strategy<Value = MessageId> {
    "[A-Za-z0-9.$%_+-]{1,20}@[a-z0-9.-]{1,12}".prop_map(|s| MessageId::new(&s).unwrap())
}

fn file() -> impl Strategy<Value = NzbFile> {
    (
        text(),
        0i64..4_000_000_000,
        text(),
        proptest::collection::vec(group_name(), 0..4),
        proptest::collection::btree_set(1u32..5000, 1..12),
        proptest::collection::vec(1u64..8_388_608, 12),
        proptest::collection::vec(message_id(), 12),
    )
        .prop_map(|(poster, date, subject, groups, numbers, sizes, ids)| {
            let mut uniq = Vec::new();
            for g in groups {
                if !uniq.contains(&g) {
                    uniq.push(g);
                }
            }
            NzbFile::new(
                poster,
                date,
                subject,
                uniq,
                numbers
                    .into_iter()
                    .zip(sizes.into_iter().zip(ids))
                    .map(|(number, (bytes, message_id))| Segment {
                        number,
                        bytes,
                        message_id,
                    })
                    .collect(),
            )
        })
}

fn meta() -> impl Strategy<Value = Meta> {
    (
        proptest::option::of(non_empty_text()),
        proptest::collection::vec(non_empty_text(), 0..3),
        proptest::option::of(non_empty_text()),
        proptest::collection::vec(non_empty_text(), 0..3),
        proptest::collection::vec(("x-[a-z]{1,6}", non_empty_text()), 0..3),
    )
        .prop_map(|(title, passwords, category, tags, other)| Meta {
            title,
            passwords,
            category,
            tags,
            other,
        })
}

fn nzb() -> impl Strategy<Value = Nzb> {
    (meta(), proptest::collection::vec(file(), 1..5)).prop_map(|(meta, files)| {
        let mut n = Nzb {
            meta,
            files,
            md5sum: String::new(),
            report: ParseReport::default(),
        };
        n.md5sum = n.compute_md5sum();
        n
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn parse_to_xml_roundtrip(n in nzb()) {
        let xml = n.to_xml();
        let back = Nzb::parse(xml.as_bytes()).unwrap();
        // files that look like duplicates are legitimately dropped by the parser
        prop_assume!(back.report.duplicate_files == 0);
        prop_assert_eq!(&back, &n);
        // and the writer is idempotent
        prop_assert_eq!(back.to_xml(), xml);
    }

    #[test]
    fn parse_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..300)) {
        let _ = Nzb::parse_plain(&bytes, 0);
    }

    #[test]
    fn truncated_documents_never_panic(n in nzb(), cut in 0.0f64..1.0) {
        let xml = n.to_xml();
        let at = (xml.len() as f64 * cut) as usize;
        let _ = Nzb::parse_plain(&xml.as_bytes()[..at], 0);
    }
}

fn sample() -> Nzb {
    let mut n = Nzb {
        meta: Meta {
            title: Some("A & B <title>".into()),
            passwords: vec!["p\"w".into()],
            category: Some("tv".into()),
            tags: vec!["t1".into()],
            other: vec![("x-k".into(), "v".into())],
        },
        files: vec![NzbFile::new(
            "me <me@x>".into(),
            1_700_000_000,
            "\"a&b.bin\" yEnc (1/1)\nline2".into(),
            vec!["alt.binaries.test".into()],
            vec![Segment {
                number: 1,
                bytes: 1234,
                message_id: MessageId::new("abc$1@news.example").unwrap(),
            }],
        )],
        md5sum: String::new(),
        report: ParseReport::default(),
    };
    n.md5sum = n.compute_md5sum();
    n
}

#[test]
fn writer_output_shape() {
    let xml = sample().to_xml();
    assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert!(xml.contains("<!DOCTYPE nzb PUBLIC"));
    assert!(xml.contains("xmlns=\"http://www.newzbin.com/DTD/2003/nzb\""));
    assert!(xml.contains("<meta type=\"title\">A &amp; B &lt;title&gt;</meta>"));
    assert!(xml.contains("subject=\"&quot;a&amp;b.bin&quot; yEnc (1/1)&#10;line2\""));
    assert!(xml.contains("<segment bytes=\"1234\" number=\"1\">abc$1@news.example</segment>"));
    assert!(xml.ends_with("</nzb>\n"));
    assert_eq!(Nzb::parse(xml.as_bytes()).unwrap(), sample());
}

#[test]
fn writer_without_meta_has_no_head() {
    let mut n = sample();
    n.meta = Meta::default();
    assert!(!n.to_xml().contains("<head>"));
    assert_eq!(Nzb::parse(n.to_xml().as_bytes()).unwrap(), n);
}

#[test]
fn writer_drops_xml_illegal_characters() {
    let mut n = sample();
    n.files[0].subject = "a\u{0}b\u{1}c\u{b}d\u{ffff}e".into();
    let back = Nzb::parse(n.to_xml().as_bytes()).unwrap();
    assert_eq!(back.files[0].subject, "abcde");
}

#[test]
fn writer_output_is_parseable_when_gzipped_too() {
    use std::io::Write;
    let n = sample();
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(n.to_xml().as_bytes()).unwrap();
    assert_eq!(Nzb::parse(&e.finish().unwrap()).unwrap(), n);
}
