//! Message-ID newtype.

use std::fmt;

/// An article Message-ID, stored **without** the surrounding angle brackets
/// (the form used in NZB files).
///
/// Construction validates that the id cannot break out of an NNTP command line.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MessageId(String);

/// The string was not usable as a Message-ID.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid message-id: {0:?}")]
pub struct InvalidMessageId(String);

impl MessageId {
    /// Parse a Message-ID, accepting both `abc@host` and `<abc@host>`.
    ///
    /// # Errors
    /// Empty ids, and ids containing whitespace, control characters, `<` or `>`
    /// inside the id, are rejected (they would corrupt the command stream).
    pub fn new(s: impl AsRef<str>) -> Result<Self, InvalidMessageId> {
        let raw = s.as_ref();
        let inner = raw
            .strip_prefix('<')
            .and_then(|r| r.strip_suffix('>'))
            .unwrap_or(raw);
        if inner.is_empty()
            || inner
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '<' || c == '>')
        {
            return Err(InvalidMessageId(raw.to_owned()));
        }
        Ok(MessageId(inner.to_owned()))
    }

    /// The id without angle brackets.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MessageId {
    /// Formats with angle brackets, as sent on the wire.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{}>", self.0)
    }
}

impl fmt::Debug for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MessageId({self})")
    }
}

impl std::str::FromStr for MessageId {
    type Err = InvalidMessageId;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        MessageId::new(s)
    }
}

impl TryFrom<&str> for MessageId {
    type Error = InvalidMessageId;
    fn try_from(s: &str) -> Result<Self, Self::Error> {
        MessageId::new(s)
    }
}

impl TryFrom<String> for MessageId {
    type Error = InvalidMessageId;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        MessageId::new(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brackets_optional() {
        assert_eq!(
            MessageId::new("a@b").unwrap(),
            MessageId::new("<a@b>").unwrap()
        );
        assert_eq!(MessageId::new("a@b").unwrap().to_string(), "<a@b>");
        assert_eq!(MessageId::new("<a@b>").unwrap().as_str(), "a@b");
    }

    #[test]
    fn rejects_injection() {
        for bad in ["", "<>", "a b", "a\r\nQUIT", "a<b", "a>b", "<a@b", "\t"] {
            assert!(MessageId::new(bad).is_err(), "{bad:?}");
        }
    }
}
