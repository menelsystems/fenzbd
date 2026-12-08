#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Compressed-input tests.

use std::io::Write;

use fenzbd_nzb::{Error, Nzb, decode_container, parse_container};

fn sample(id: &str) -> String {
    format!(
        r#"<nzb><file poster="p" date="100" subject="&quot;{id}.bin&quot;"><groups><group>g</group></groups><segments><segment bytes="10" number="1">{id}@x</segment></segments></file></nzb>"#
    )
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

fn bzip2(data: &[u8]) -> Vec<u8> {
    let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        if name.ends_with('/') {
            w.add_directory(*name, opts).unwrap();
        } else {
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
    }
    w.finish().unwrap().into_inner()
}

#[test]
fn plain_passes_through() {
    let out = decode_container(b"<nzb/>", Some("dir/a.nzb")).unwrap();
    assert_eq!(out, [("a.nzb".to_owned(), b"<nzb/>".to_vec())]);
    let out = decode_container(b"<nzb/>", None).unwrap();
    assert_eq!(out[0].0, "");
}

#[test]
fn gzip_input() {
    let xml = sample("one");
    let gz = gzip(xml.as_bytes());
    let out = decode_container(&gz, Some("a.nzb.gz")).unwrap();
    assert_eq!(out, [("a.nzb".to_owned(), xml.into_bytes())]);
    let nzb = Nzb::parse(&gz).unwrap();
    assert_eq!(nzb.files[0].segments[0].message_id.as_str(), "one@x");
}

#[test]
fn gzip_in_disguise_and_uppercase_suffix() {
    let gz = gzip(sample("one").as_bytes());
    let out = decode_container(&gz, Some("A.NZB")).unwrap();
    assert_eq!(out[0].0, "A.NZB");
    let out = decode_container(&gz, Some("A.NZB.GZ")).unwrap();
    assert_eq!(out[0].0, "A.NZB");
}

#[test]
fn bzip2_input() {
    let bz = bzip2(sample("two").as_bytes());
    let out = decode_container(&bz, Some("b.nzb.bz2")).unwrap();
    assert_eq!(out[0].0, "b.nzb");
    assert_eq!(
        Nzb::parse(&bz).unwrap().files[0].segments[0]
            .message_id
            .as_str(),
        "two@x"
    );
}

#[test]
fn multi_member_gzip() {
    let mut data = gzip(b"<nzb>");
    data.extend(gzip(sample("m").trim_start_matches("<nzb>").as_bytes()));
    let out = decode_container(&data, None).unwrap();
    assert_eq!(out[0].1, sample("m").into_bytes());
}

#[test]
fn zip_with_one_nzb() {
    let z = zip(&[
        ("readme.txt", b"hi"),
        ("sub/", b""),
        ("sub/Movie.NZB", sample("z1").as_bytes()),
    ]);
    let out = decode_container(&z, Some("pack.zip")).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, "Movie.NZB");
    assert!(Nzb::parse(&z).is_ok());
}

#[test]
fn zip_with_several_nzbs() {
    let z = zip(&[
        ("a.nzb", sample("a").as_bytes()),
        ("b.nzb", sample("b").as_bytes()),
        ("c.nzb", b"<broken"),
    ]);
    let all = parse_container(&z, Some("x.zip")).unwrap();
    let names: Vec<_> = all.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["a.nzb", "b.nzb"]);
    assert_eq!(all[1].1.files[0].segments[0].message_id.as_str(), "b@x");
    // `Nzb::parse` returns the first
    assert_eq!(
        Nzb::parse(&z).unwrap().files[0].segments[0]
            .message_id
            .as_str(),
        "a@x"
    );
}

#[test]
fn zip_without_nzb() {
    let z = zip(&[("a.txt", b"x")]);
    assert!(matches!(
        decode_container(&z, None),
        Err(Error::NoNzbInArchive)
    ));
}

#[test]
fn zip_with_only_broken_nzbs_reports_error() {
    let z = zip(&[("a.nzb", b"nope")]);
    assert!(matches!(parse_container(&z, None), Err(Error::Xml { .. })));
}

#[test]
fn corrupt_containers() {
    let gz = gzip(sample("x").as_bytes());
    assert!(matches!(
        decode_container(&gz[..gz.len() / 2], None),
        Err(Error::Decompress { kind: "gzip", .. })
    ));
    assert!(matches!(
        decode_container(b"\x1f\x8bgarbage", None),
        Err(Error::Decompress { kind: "gzip", .. })
    ));
    assert!(matches!(
        decode_container(b"BZhgarbage", None),
        Err(Error::Decompress { kind: "bzip2", .. })
    ));
    assert!(matches!(
        decode_container(b"PK\x03\x04garbage", None),
        Err(Error::Decompress { kind: "zip", .. })
    ));
}

#[test]
fn gzip_bomb_hits_the_size_cap() {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let chunk = vec![0u8; 1 << 20];
    for _ in 0..=(fenzbd_nzb::MAX_DECODED_SIZE >> 20) {
        e.write_all(&chunk).unwrap();
    }
    let gz = e.finish().unwrap();
    assert!(gz.len() < 4 << 20);
    assert!(matches!(
        decode_container(&gz, Some("bomb.nzb.gz")),
        Err(Error::TooLarge { .. })
    ));
    assert!(matches!(Nzb::parse(&gz), Err(Error::TooLarge { .. })));
}

#[test]
fn oversized_plain_input_is_rejected() {
    let big = vec![b' '; fenzbd_nzb::MAX_DECODED_SIZE as usize + 1];
    assert!(matches!(
        decode_container(&big, None),
        Err(Error::TooLarge { .. })
    ));
}

#[test]
fn zip_skips_unreadable_members() {
    let mut z = zip(&[
        ("bad.nzb", sample("bad").as_bytes()),
        ("good.nzb", sample("good").as_bytes()),
    ]);
    // Corrupt the first member's compressed data (just after its 30+name-byte header).
    let pos = 30 + "bad.nzb".len() + 4;
    for b in &mut z[pos..pos + 8] {
        *b ^= 0xff;
    }
    let all = parse_container(&z, None).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].0, "good.nzb");
}
