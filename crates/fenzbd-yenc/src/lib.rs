//! yEnc / UU decoding and yEnc encoding for NNTP article bodies.
//!
//! # Input contract
//!
//! Decoders take the article **body** as delivered by the NNTP layer: the
//! terminating `".\r\n"` has been removed, but the body has *not* necessarily been
//! dot-unstuffed. Every decode function therefore takes a [`Dots`] argument:
//!
//! * [`Dots::Stuffed`]: raw NNTP body; a line beginning with `..` has its first dot
//!   removed before interpretation.
//! * [`Dots::Unstuffed`]: the caller already unstuffed (or the transport never
//!   stuffed); lines are used verbatim.
//!
//! Both CRLF and bare LF line endings are accepted. Junk lines before the
//! `=ybegin` / `begin` line are skipped.
//!
//! # Salvaging damaged articles
//!
//! Like sabnzbd, the decoder prefers keeping data over discarding it. Only an
//! article with no recognisable header, or one that decodes to zero bytes, is an
//! [`Error`]. Everything else (missing `=yend`, size mismatches, CRC mismatches,
//! bad UU lines) returns `Ok` with the data and a non-empty [`Info::damage`] list;
//! check [`Info::is_damaged`] / [`Info::verification`].
//!
//! # Usage
//!
//! ```
//! use fenzbd_yenc::{decode, encode_part, Dots, EncodeOptions, Verification};
//!
//! let wire = encode_part(b"hello world", &EncodeOptions::new("hello.txt"));
//! let d = decode(&wire, Dots::Unstuffed).unwrap();
//! assert_eq!(d.data, b"hello world");
//! assert_eq!(d.verification(), Verification::Match);
//!
//! // Hot path: reuse a buffer. Decoded bytes are *appended* to it.
//! let mut buf = Vec::new();
//! let info = fenzbd_yenc::decode_into(&wire, Dots::Unstuffed, &mut buf).unwrap();
//! assert!(info.crc_ok());
//! ```
//!
//! # Encoding (fixtures, mock server)
//!
//! [`encode_part`] produces a complete `=ybegin`/`=ypart`/`=yend` body with CRLF
//! line endings; [`dot_stuff`] prepares it for NNTP transmission. [`encode_uu`]
//! produces a UU body.

mod decode;
mod encode;
mod parse;
mod types;
mod uu;

pub use decode::{decode, decode_into};
pub use encode::{EncodeOptions, PartSpec, dot_stuff, encode_part, encode_uu};
pub use types::{
    Damage, Decoded, Dots, Encoding, Error, Header, Info, PartRange, Trailer, Verification,
};
pub use uu::{decode_uu, decode_uu_into};
