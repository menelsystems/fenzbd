//! [`Size`]: a byte count that also reads with units (`100M`, `1.5G`).

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A byte count (or bytes per second). Written as an integer; read from an integer or a
/// string with a binary unit suffix (`K`, `M`, `G`, `T`), so `100M` works in the file and the
/// environment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Size(pub u64);

impl Size {
    /// Parses `text`: a number with an optional unit. `None` when it isn't one.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim();
        if t.is_empty() {
            return Some(Self(0));
        }
        let (num, unit) = t
            .find(|c: char| c.is_ascii_alphabetic())
            .map_or((t, ""), |i| (&t[..i], &t[i..]));
        let num: f64 = num.trim().parse().ok()?;
        let shift = match unit
            .trim()
            .to_ascii_uppercase()
            .trim_end_matches(['B', 'I'])
        {
            "" => 0,
            "K" => 10,
            "M" => 20,
            "G" => 30,
            "T" => 40,
            "P" => 50,
            _ => return None,
        };
        if !num.is_finite() || num < 0.0 {
            return None;
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        Some(Self((num * (1u64 << shift) as f64).round() as u64))
    }
}

impl Serialize for Size {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(self.0)
    }
}

impl<'de> Deserialize<'de> for Size {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Size;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a byte count, optionally with a unit like 100M")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Size, E> {
                Ok(Size(v))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Size, E> {
                u64::try_from(v)
                    .map(Size)
                    .map_err(|_| E::custom("a size can't be negative"))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Size, E> {
                Size::parse(&v.to_string()).ok_or_else(|| E::custom("not a size"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Size, E> {
                Size::parse(v).ok_or_else(|| E::custom(format!("not a size: {v:?}")))
            }
        }
        d.deserialize_any(V)
    }
}

#[cfg(test)]
mod tests {
    use super::Size;

    #[test]
    fn parses_units() {
        assert_eq!(Size::parse("100M"), Some(Size(100 << 20)));
        assert_eq!(Size::parse("1.5G"), Some(Size(3 << 29)));
        assert_eq!(Size::parse("2 KiB"), Some(Size(2048)));
        assert_eq!(Size::parse("512"), Some(Size(512)));
        assert_eq!(Size::parse(""), Some(Size(0)));
        assert_eq!(Size::parse("lots"), None);
        assert_eq!(Size::parse("-1M"), None);
    }
}
