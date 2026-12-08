//! Property tests: encode -> decode round trips.

#![allow(clippy::unwrap_used)]

use fenzbd_yenc::{Dots, EncodeOptions, Verification, decode, dot_stuff, encode_part, encode_uu};
use proptest::prelude::*;

/// Regression: a UU line of 14 bytes can start with `..` (length char '.'), which
/// is only valid input for the Stuffed decoder after dot-stuffing.
#[test]
fn uu_roundtrip_every_length() {
    for n in 1..=200usize {
        let data: Vec<u8> = (0..n).map(|i| (i * 7 + 56) as u8).collect();
        let wire = encode_uu(&data, "u.bin");
        let u = decode(&wire, Dots::Unstuffed).unwrap();
        assert_eq!(u.data, data, "unstuffed n={n}");
        let s = decode(&dot_stuff(&wire), Dots::Stuffed).unwrap();
        assert_eq!(s.data, data, "stuffed n={n}");
    }
    // 14 bytes whose first six bits are 14 give a literal ".." line.
    let data = [56u8; 14];
    let wire = encode_uu(&data, "u");
    assert!(wire.windows(3).any(|w| w == b"\n.."));
    assert_eq!(decode(&dot_stuff(&wire), Dots::Stuffed).unwrap().data, data);
}

proptest! {
    #[test]
    fn roundtrip_any_data_any_line_length(
        data in prop::collection::vec(any::<u8>(), 1..4000),
        ll in 2usize..300,
        stuffed in any::<bool>(),
    ) {
        let wire = encode_part(&data, &EncodeOptions::new("p.bin").line_length(ll));
        let (wire, dots) = if stuffed { (dot_stuff(&wire), Dots::Stuffed) } else { (wire, Dots::Unstuffed) };
        let d = decode(&wire, dots).unwrap();
        prop_assert_eq!(&d.data, &data);
        prop_assert_eq!(d.verification(), Verification::Match);
        prop_assert!(!d.is_damaged());
    }

    #[test]
    fn roundtrip_biased_to_critical_bytes(
        data in prop::collection::vec(prop::sample::select(vec![0u8, 4, 214, 223, 19, 227, 1]), 1..2000),
        ll in 2usize..40,
    ) {
        let wire = encode_part(&data, &EncodeOptions::new("c").line_length(ll));
        let d = decode(&dot_stuff(&wire), Dots::Stuffed).unwrap();
        prop_assert_eq!(&d.data, &data);
        prop_assert!(d.crc_ok());
    }

    #[test]
    fn lf_only_line_endings(data in prop::collection::vec(any::<u8>(), 1..2000)) {
        let wire = encode_part(&data, &EncodeOptions::new("lf"));
        // Raw CRs never appear in encoded data (they are escaped), so dropping them is safe.
        let lf: Vec<u8> = wire.iter().copied().filter(|&b| b != b'\r').collect();
        let d = decode(&lf, Dots::Unstuffed).unwrap();
        prop_assert_eq!(&d.data, &data);
    }

    #[test]
    fn multipart_reassembly(
        data in prop::collection::vec(any::<u8>(), 1..6000),
        part_size in 1usize..1500,
        ll in 2usize..200,
    ) {
        let total = data.len().div_ceil(part_size) as u32;
        let mut file = vec![0u8; data.len()];
        for (i, chunk) in data.chunks(part_size).enumerate() {
            let off = (i * part_size) as u64;
            let opts = EncodeOptions::new("m.bin").line_length(ll)
                .part(i as u32 + 1, total, off, data.len() as u64);
            let d = decode(&dot_stuff(&encode_part(chunk, &opts)), Dots::Stuffed).unwrap();
            prop_assert!(d.crc_ok());
            prop_assert_eq!(d.offset(), off);
            prop_assert_eq!(d.header.part, Some(i as u32 + 1));
            let o = d.offset() as usize;
            file[o..o + d.data.len()].copy_from_slice(&d.data);
        }
        prop_assert_eq!(file, data);
    }

    #[test]
    fn single_bit_corruption_never_panics(
        data in prop::collection::vec(any::<u8>(), 1..1000),
        pos in any::<prop::sample::Index>(),
        bit in 0u8..8,
    ) {
        let mut wire = encode_part(&data, &EncodeOptions::new("x"));
        let i = pos.index(wire.len());
        wire[i] ^= 1 << bit;
        let _ = decode(&wire, Dots::Stuffed);
    }

    #[test]
    fn uu_roundtrip(data in prop::collection::vec(any::<u8>(), 1..3000)) {
        let wire = encode_uu(&data, "u.bin");
        let u = decode(&wire, Dots::Unstuffed).unwrap();
        prop_assert_eq!(&u.data, &data);
        let d = decode(&dot_stuff(&wire), Dots::Stuffed).unwrap();
        prop_assert_eq!(&d.data, &data);
        prop_assert!(!d.is_damaged());
    }

    #[test]
    fn arbitrary_garbage_never_panics(body in prop::collection::vec(any::<u8>(), 0..500)) {
        let _ = decode(&body, Dots::Stuffed);
        let _ = decode(&body, Dots::Unstuffed);
        let _ = fenzbd_yenc::decode_uu(&body, Dots::Stuffed);
    }
}
