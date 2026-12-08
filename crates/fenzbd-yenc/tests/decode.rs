//! Behavioural tests: hand-written articles, damage handling, UU (ported from
//! sabnzbd's tests/test_decoder.py where the behaviour is kept).

#![allow(clippy::unwrap_used)]

use fenzbd_yenc::{
    Damage, Dots, EncodeOptions, Encoding, Error, Verification, decode, decode_into, decode_uu,
    dot_stuff, encode_part, encode_uu,
};

fn payload(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 + i / 7) as u8).collect()
}

/// yEnc-encode `data` without line breaks (for hand-written articles).
fn raw_encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for &b in data {
        let e = b.wrapping_add(42);
        if [0, 10, 13, 61].contains(&e) {
            out.extend([b'=', e.wrapping_add(64)]);
        } else {
            out.push(e);
        }
    }
    out
}

#[test]
fn single_part_basic() {
    let data = payload(1000);
    let wire = encode_part(&data, &EncodeOptions::new("a file.bin"));
    let d = decode(&wire, Dots::Unstuffed).unwrap();
    assert_eq!(d.data, data);
    assert_eq!(d.encoding, Encoding::Yenc);
    assert_eq!(d.header.name, "a file.bin");
    assert_eq!(d.header.size, Some(1000));
    assert_eq!(d.header.line, Some(128));
    assert_eq!(d.part, None);
    assert!(d.crc_ok() && !d.is_damaged());
    assert_eq!(d.offset(), 0);
}

#[test]
fn multipart_offsets_and_crc() {
    let data = payload(500);
    let opts = EncodeOptions::new("f.rar").part(2, 4, 500, 2000);
    let d = decode(&encode_part(&data, &opts), Dots::Unstuffed).unwrap();
    assert_eq!(d.header.part, Some(2));
    assert_eq!(d.header.total, Some(4));
    let r = d.part.unwrap();
    assert_eq!((r.begin, r.end, r.offset(), r.len()), (501, 1000, 500, 500));
    assert_eq!(d.offset(), 500);
    assert_eq!(d.trailer.unwrap().part, Some(2));
    assert_eq!(d.verification(), Verification::Match);
}

#[test]
fn handwritten_lf_only_with_odd_header() {
    // Name with spaces and trailing junk whitespace, params in odd order, LF endings.
    let mut body = b"=ybegin size=3 line=128 name=My Movie [1/2].mkv  \t\n".to_vec();
    body.extend(raw_encode(&[1, 2, 3]));
    body.extend(b"\n=yend size=3\n");
    let d = decode(&body, Dots::Unstuffed).unwrap();
    assert_eq!(d.data, [1, 2, 3]);
    assert_eq!(d.header.name, "My Movie [1/2].mkv");
    assert!(d.trailer.is_some());
    assert_eq!(d.verification(), Verification::Missing);
    assert!(!d.is_damaged());
}

#[test]
fn name_keyword_inside_name_and_non_utf8() {
    let d = decode(
        b"=ybegin line=128 size=1 name=x name=y.bin\r\nk\r\n=yend size=1\r\n",
        Dots::Unstuffed,
    )
    .unwrap();
    assert_eq!(d.header.name, "x name=y.bin");
    let d = decode(
        b"=ybegin line=128 size=1 name=caf\xe9.bin\r\nk\r\n=yend size=1\r\n",
        Dots::Unstuffed,
    )
    .unwrap();
    assert_eq!(d.header.name, "caf\u{e9}.bin");
}

#[test]
fn junk_before_header_and_after_yend_ignored() {
    let data = payload(50);
    let mut body = b"some junk\r\nmore junk\r\n".to_vec();
    body.extend(encode_part(&data, &EncodeOptions::new("x")));
    body.extend_from_slice(b"trailing junk\r\n");
    let d = decode(&body, Dots::Unstuffed).unwrap();
    assert_eq!(d.data, data);
    assert!(d.crc_ok());
}

#[test]
fn no_header_is_error() {
    assert_eq!(decode(b"", Dots::Stuffed), Err(Error::NoHeader));
    assert_eq!(
        decode(b"hello\r\nworld\r\n", Dots::Stuffed),
        Err(Error::NoHeader)
    );
    assert_eq!(
        decode(b"=ybeginx name=a\r\nabc\r\n", Dots::Stuffed),
        Err(Error::NoHeader)
    );
}

#[test]
fn header_without_data_is_error() {
    assert_eq!(
        decode(
            b"=ybegin line=128 size=1 name=a\r\n=yend size=0\r\n",
            Dots::Stuffed
        ),
        Err(Error::NoData(Encoding::Yenc))
    );
}

#[test]
fn truncated_before_yend_salvages_data() {
    let data = payload(2000);
    let wire = encode_part(&data, &EncodeOptions::new("t.bin"));
    let cut = wire.len() / 2;
    let d = decode(&wire[..cut], Dots::Unstuffed).unwrap();
    assert!(d.is_damaged());
    assert!(d.damage.contains(&Damage::TruncatedBeforeYend));
    assert_eq!(d.verification(), Verification::Missing);
    // Everything but possibly the cut-off last line is a prefix of the original.
    assert!(!d.data.is_empty());
    assert!(data.starts_with(&d.data[..d.data.len() - 1]));
}

#[test]
fn crc_mismatch_flagged_but_data_kept() {
    let data = payload(300);
    let mut wire = encode_part(&data, &EncodeOptions::new("c.bin"));
    // Corrupt the first data byte (after the =ybegin line) to a plain, non-escape char.
    let i = wire.iter().position(|&b| b == b'\n').unwrap() + 1;
    wire[i] = if wire[i] == b'A' { b'B' } else { b'A' };
    let d = decode(&wire, Dots::Unstuffed).unwrap();
    assert_eq!(d.data.len(), 300);
    assert!(matches!(d.verification(), Verification::Mismatch { .. }));
    assert!(!d.crc_ok());
    assert!(d.is_damaged());
}

#[test]
fn size_mismatch_detected_when_line_lost() {
    let data = payload(1000);
    let wire = encode_part(&data, &EncodeOptions::new("s.bin"));
    // Drop the second data line.
    let mut lines: Vec<&[u8]> = wire.split_inclusive(|&b| b == b'\n').collect();
    lines.remove(2);
    let d = decode(&lines.concat(), Dots::Unstuffed).unwrap();
    assert!(
        d.damage
            .iter()
            .any(|x| matches!(x, Damage::SizeMismatch { .. }))
    );
    assert!(!d.crc_ok());
}

#[test]
fn missing_ypart_flagged() {
    let body = b"=ybegin part=1 total=2 line=128 size=10 name=a\r\nkkk\r\n=yend size=3 part=1\r\n";
    let d = decode(body, Dots::Unstuffed).unwrap();
    assert!(d.damage.contains(&Damage::MissingPartLine));
}

#[test]
fn bad_part_range_flagged() {
    let body = b"=ybegin part=1 total=2 line=128 size=10 name=a\r\n=ypart begin=9 end=3\r\nkkk\r\n=yend size=3 part=1\r\n";
    let d = decode(body, Dots::Unstuffed).unwrap();
    assert!(d.damage.contains(&Damage::BadPartRange));
}

fn whole_part_article(size_in_begin: u64) -> Vec<u8> {
    let data = payload(10);
    let crc = crc32fast::hash(&data);
    let mut w = format!(
        "=ybegin part=1 total=1 line=128 size={size_in_begin} name=a\r\n=ypart begin=1 end=10\r\n"
    )
    .into_bytes();
    w.extend(raw_encode(&data));
    w.extend(format!("\r\n=yend size=10 part=1 crc32={crc:08x}\r\n").bytes());
    w
}

#[test]
fn multipart_without_pcrc_uses_crc32_only_if_whole_file() {
    // The part covers the whole file: crc32 applies.
    let d = decode(&whole_part_article(10), Dots::Unstuffed).unwrap();
    assert_eq!(d.verification(), Verification::Match);
    // The part is a slice of a larger file: crc32 says nothing about it.
    let d = decode(&whole_part_article(20), Dots::Unstuffed).unwrap();
    assert_eq!(d.verification(), Verification::Missing);
}

#[test]
fn uppercase_crc_hex() {
    let data = vec![0u8; 4];
    let crc = crc32fast::hash(&data);
    let w = encode_part(&data, &EncodeOptions::new("z"));
    let s = String::from_utf8(w).unwrap();
    let up = s.replace(&format!("{crc:08x}"), &format!("{crc:08X}"));
    assert!(decode(up.as_bytes(), Dots::Unstuffed).unwrap().crc_ok());
}

// ---- dot stuffing ----

#[test]
fn dot_stuffing_roundtrip_with_dot_heavy_data() {
    // Byte 4 + 42 = '.'
    let data = vec![4u8; 1000];
    let wire = encode_part(&data, &EncodeOptions::new("dots").line_length(8));
    let d = decode(&dot_stuff(&wire), Dots::Stuffed).unwrap();
    assert_eq!(d.data, data);
    assert!(d.crc_ok());
}

#[test]
fn dot_stuff_doubles_only_line_leading_dots() {
    assert_eq!(
        dot_stuff(b".a\r\nb.\r\n.\r\n..x"),
        b"..a\r\nb.\r\n..\r\n...x"
    );
    assert_eq!(dot_stuff(b""), b"");
}

#[test]
fn stuffed_vs_unstuffed_interpretation() {
    // A (non-standard but legal) encoder that leaves '.' unescaped at line start.
    // '.' on the wire decodes to 4.
    let stuffed = b"=ybegin line=128 size=2 name=d\r\n..\r\n=yend size=1\r\n";
    let d = decode(stuffed, Dots::Stuffed).unwrap();
    assert_eq!(d.data, [4]);
    let d = decode(stuffed, Dots::Unstuffed).unwrap();
    assert_eq!(d.data, [4, 4]);
}

#[test]
fn encoder_never_leaves_dot_or_space_at_line_edges() {
    let data: Vec<u8> = (0..20_000).map(|i| [4u8, 214, 223, 0, 19][i % 5]).collect();
    for ll in [2usize, 3, 5, 16, 64, 128] {
        let wire = encode_part(&data, &EncodeOptions::new("e").line_length(ll));
        for line in wire.split(|&b| b == b'\n') {
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() || line.starts_with(b"=y") {
                continue;
            }
            assert_ne!(line[0], b'.');
            assert!(!b" \t".contains(&line[0]));
            assert!(!b" \t".contains(line.last().unwrap()));
            assert!(line.len() <= ll + 1, "line {} > {}", line.len(), ll + 1);
        }
        let d = decode(&wire, Dots::Unstuffed).unwrap();
        assert_eq!(d.data, data);
    }
}

// ---- UU ----

fn uu_line(data: &[u8]) -> Vec<u8> {
    let enc = encode_uu(data, "x");
    enc.split(|&b| b == b'\n')
        .nth(1)
        .unwrap()
        .strip_suffix(b"\r")
        .unwrap()
        .to_vec()
}

#[test]
fn uu_roundtrip_autodetect() {
    for n in [1usize, 2, 3, 44, 45, 46, 100, 1000] {
        let data = payload(n);
        let wire = encode_uu(&data, "my file.bin");
        let d = decode(&wire, Dots::Unstuffed).unwrap();
        assert_eq!(d.encoding, Encoding::Uu);
        assert_eq!(d.header.name, "my file.bin");
        assert_eq!(d.data, data, "n={n}");
        assert!(!d.is_damaged());
        assert_eq!(d.verification(), Verification::Missing);
    }
}

#[test]
fn uu_begin_variants() {
    for begin in [
        &b"begin 644 nospace.bin"[..],
        b"begin 444 filename with spaces.txt",
        b"BEGIN 644 foobar",
        b"begin 0755 shell.sh",
    ] {
        let mut body = b"\r\n\r\n".to_vec(); // blank lines are fine
        body.extend(begin);
        body.extend(b"\r\n");
        body.extend(uu_line(b"hello"));
        body.extend(b"\r\n`\r\nend\r\n");
        let d = decode(&body, Dots::Stuffed).unwrap();
        assert_eq!(d.data, b"hello");
    }
}

#[test]
fn uu_bad_begin_lines_not_detected() {
    for bad in [
        &b""[..],
        b"being 644 foobar",
        b"x-header: begin 644 foobar",
        b"begin",
        b"begin ABC DEF",
        b"begin 755",
        b"begin 644 \t \t",
    ] {
        let mut body = bad.to_vec();
        body.extend(b"\r\n\r\n\r\n\r\n");
        assert_eq!(
            decode(&body, Dots::Stuffed),
            Err(Error::NoHeader),
            "{bad:?}"
        );
    }
}

#[test]
fn uu_short_data_is_error() {
    assert_eq!(
        decode_uu(b"\r\n", Dots::Stuffed),
        Err(Error::NoData(Encoding::Uu))
    );
    assert_eq!(
        decode(b"begin 644 a\r\n\r\n", Dots::Stuffed),
        Err(Error::NoData(Encoding::Uu))
    );
}

#[test]
fn uu_dot_stuffed_line_and_continuation_parts() {
    // 14 bytes gives length char 46 == '.', so the line needs stuffing.
    let line = uu_line(&[0u8; 14]);
    assert_eq!(line[0], b'.');
    let mut body = b"begin 644 f\r\n".to_vec();
    body.extend(b".");
    body.extend(&line);
    body.extend(b"\r\n");
    assert_eq!(decode(&body, Dots::Stuffed).unwrap().data, [0u8; 14]);

    // Continuation part: no begin line.
    let mut mid = Vec::new();
    for c in payload(90).chunks(45) {
        mid.extend(uu_line(c));
        mid.extend(b"\r\n");
    }
    let d = decode_uu(&mid, Dots::Stuffed).unwrap();
    assert_eq!(d.data, payload(90));
    assert_eq!(d.header.name, "");
    // Not auto-detected by the generic decoder.
    assert_eq!(decode(&mid, Dots::Stuffed), Err(Error::NoHeader));
}

#[test]
fn uu_non_ascii_line_is_damaged_but_salvaged() {
    let good: Vec<u8> = payload(45);
    let mut body = b"begin 644 f\r\n".to_vec();
    body.extend(uu_line(&good));
    body.extend(b"\r\n");
    let mut bad = uu_line(&good);
    bad.splice(10..10, "\u{432}\u{430}\u{448}\u{435}".bytes());
    body.extend(bad);
    body.extend(b"\r\n");
    let d = decode(&body, Dots::Stuffed).unwrap();
    assert_eq!(d.data, good);
    assert!(d.damage.contains(&Damage::BadUuLine));
}

// ---- performance sanity ----

#[test]
fn decode_ten_megabytes_quickly() {
    let mut x = 0x1234_5678u32;
    let data: Vec<u8> = (0..10_000_000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect();
    let wire = dot_stuff(&encode_part(&data, &EncodeOptions::new("big.bin")));
    let mut buf = Vec::new();
    let t = std::time::Instant::now();
    for _ in 0..3 {
        buf.clear();
        let info = decode_into(&wire, Dots::Stuffed, &mut buf).unwrap();
        assert!(info.crc_ok());
    }
    let el = t.elapsed();
    assert_eq!(buf, data);
    // Very loose bound (>30x slack over typical timings, even in a debug-ish build).
    assert!(el.as_secs_f64() < 20.0, "decoding 3x10MB took {el:?}");
}

#[test]
fn escape_at_end_of_line_carries_to_next_line() {
    // Data [5, 214, 7]: wire = '/', "=" + '@', '1'. Split the escape across lines.
    let want = [5u8, 214, 7];
    for eol in ["\r\n", "\n"] {
        let body = b"=ybegin line=2 size=3 name=e\r\n/=".to_vec();
        let mut b = body;
        b.extend(eol.bytes());
        b.extend(b"@1");
        b.extend(eol.bytes());
        b.extend(b"=yend size=3\r\n");
        let d = decode(&b, Dots::Unstuffed).unwrap();
        assert_eq!(d.data, want, "eol {eol:?}");
        assert!(!d.is_damaged());
    }
}

#[test]
fn escaped_byte_at_line_start_is_not_a_control_line() {
    // Pending escape followed by a line beginning "=yend" must not terminate:
    // first '=' ends line 1, so line 2's leading '=' is the escaped byte.
    let b = b"=ybegin line=2 size=3 name=e\r\nA=\r\n=yend size=2\r\n=yend size=2\r\n";
    let d = decode(b, Dots::Unstuffed).unwrap();
    // 'A' -> 23; '=' escaped -> 61-106 wrapping = 211; then "yend size=2" is data.
    assert_eq!(d.data[0], b'A'.wrapping_sub(42));
    assert_eq!(d.data[1], b'='.wrapping_sub(106));
    assert!(d.data.len() > 2);
}

#[test]
fn unknown_y_lines_are_data() {
    let b = b"=ybegin line=2 size=3 name=e\r\n=yfoo\r\n=yend size=4\r\n";
    let d = decode(b, Dots::Unstuffed).unwrap();
    // "=yfoo": '=' escapes 'y', then "foo" plain.
    assert_eq!(d.data.len(), 4);
    assert_eq!(d.data[0], b'y'.wrapping_sub(106));
    assert!(d.trailer.is_some());
}

#[test]
fn stuffed_dot_dot_line_in_body() {
    // ".." at line start in stuffed input is one dot byte; verify via encoder + stuffing
    // of data whose encoding yields a raw '.' mid-stream line start (hand-built).
    let b = b"=ybegin line=128 size=3 name=e\r\n..x\r\n=yend size=2\r\n";
    let d = decode(b, Dots::Stuffed).unwrap();
    assert_eq!(d.data, [b'.'.wrapping_sub(42), b'x'.wrapping_sub(42)]);
}

#[test]
fn name_with_trailing_spaces_and_crc32() {
    let data = payload(20);
    let crc = crc32fast::hash(&data);
    let mut b = b"=ybegin line=128 size=20 name=trail.bin   \r\n".to_vec();
    b.extend(raw_encode(&data));
    b.extend(format!("\r\n=yend size=20 crc32={crc:08x}\r\n").bytes());
    let d = decode(&b, Dots::Unstuffed).unwrap();
    assert_eq!(d.header.name, "trail.bin");
    assert_eq!(d.verification(), Verification::Match);
}

#[test]
fn empty_data_encode_is_documented_zero_range() {
    let opts = EncodeOptions::new("e").part(1, 1, 0, 0);
    let w = encode_part(&[], &opts);
    assert!(String::from_utf8_lossy(&w).contains("=ypart begin=1 end=0"));
    assert_eq!(
        decode(&w, Dots::Unstuffed),
        Err(Error::NoData(Encoding::Yenc))
    );
}
