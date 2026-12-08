//! The `!!!encoded!!!` password obfuscation of old sabnzbd versions.
//!
//! Current sabnzbd writes passwords in plain text; the encoded form is only read
//! from older files. [`decode_password`] therefore accepts both forms, and
//! [`encode_password`] is provided for compatibility (it is never used on write).

const PREFIX: &str = "!!!encoded!!!";

/// Decode a stored password. Plain values are returned unchanged; a malformed
/// encoded value yields an empty string (as sabnzbd does).
#[must_use]
pub fn decode_password(stored: &str) -> String {
    let Some(rest) = stored.strip_prefix(PREFIX) else {
        return stored.to_owned();
    };
    let chars: Vec<char> = rest.chars().collect();
    let mut out = String::new();
    for pair in chars.chunks(2) {
        let text: String = pair.iter().collect();
        // Python's int(x, 16) accepts surrounding whitespace ("%2x" pads with spaces).
        let Ok(code) = u32::from_str_radix(text.trim(), 16) else {
            return String::new();
        };
        if text.trim().is_empty() {
            return String::new();
        }
        let Some(c) = char::from_u32(code) else {
            return String::new();
        };
        out.push(c);
    }
    out
}

/// Encode a password the way sabnzbd did: only passwords containing `#`, a
/// control/space character or a non-ASCII character are encoded.
#[must_use]
pub fn encode_password(plain: &str) -> String {
    let needs = plain
        .chars()
        .any(|c| c == '#' || (c as u32) < 33 || (c as u32) > 126);
    if !needs {
        return plain.to_owned();
    }
    let mut out = String::from(PREFIX);
    for c in plain.chars() {
        out.push_str(&format!("{:>2x}", c as u32));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_passes_through() {
        assert_eq!(decode_password("secret"), "secret");
        assert_eq!(encode_password("secret"), "secret");
    }

    #[test]
    fn encoded_roundtrip_with_hash_and_space() {
        let enc = encode_password("pa ss#1");
        assert!(enc.starts_with(PREFIX));
        assert_eq!(decode_password(&enc), "pa ss#1");
    }

    #[test]
    fn space_padded_pairs_decode() {
        // '\t' = 9 -> " 9"
        assert_eq!(decode_password("!!!encoded!!! 961"), "\ta");
    }

    #[test]
    fn invalid_encoded_is_empty() {
        assert_eq!(decode_password("!!!encoded!!!zz"), "");
    }

    #[test]
    fn latin1_roundtrip_and_wide_char_bug() {
        let enc = encode_password("é");
        assert_eq!(decode_password(&enc), "é");
        // Characters above 255 encode to 3+ hex digits and do not round-trip (sabnzbd bug).
        let wide = encode_password("\u{20ac}");
        assert_ne!(decode_password(&wide), "\u{20ac}");
    }
}
