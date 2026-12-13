//! Error type for the whole crate.

use std::path::PathBuf;

/// Everything that can go wrong while reading, validating or writing configuration.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The ini text is not valid configobj syntax.
    #[error("ini syntax error on line {line}: {msg}")]
    Syntax {
        /// 1-based line number.
        line: usize,
        /// What was wrong.
        msg: String,
    },
    /// A value cannot be written in configobj syntax (it contains both quote kinds
    /// and both triple-quote kinds, or a newline inside a list element).
    #[error("value {0:?} cannot be safely quoted")]
    Unquotable(String),
    /// The file was written by a newer version of the program.
    #[error("incorrect config version {found} (supported: up to {supported})")]
    UnsupportedVersion {
        /// Version found in the file.
        found: i64,
        /// Newest version understood.
        supported: i64,
    },
    /// The file is not valid UTF-8.
    #[error("config file is not valid UTF-8")]
    Encoding,
    /// A filesystem operation failed.
    #[error("{op} {}: {source}", path.display())]
    Io {
        /// What we tried to do (`read`, `write`, ...).
        op: &'static str,
        /// The file involved.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// Neither the config file nor its backup could be parsed.
    #[error("{} is not a valid configuration file: {reason}", path.display())]
    InvalidFile {
        /// The file.
        path: PathBuf,
        /// Why parsing failed.
        reason: String,
    },
    /// `misc.config_lock` is set; saving and API changes are refused.
    #[error("configuration locked")]
    Locked,
    /// Unknown section or keyword in a generic get/set call.
    #[error("config item does not exist")]
    UnknownItem,
    /// A value was rejected by an option's validator.
    #[error("invalid value for {section}.{key}")]
    InvalidValue {
        /// Section name.
        section: String,
        /// Option keyword.
        key: String,
    },
    /// The requested operation is not supported for that section.
    #[error("not implemented")]
    NotImplemented,
    /// The configuration failed whole-config validation.
    #[error("invalid configuration: {}", .0.join("; "))]
    Invalid(Vec<String>),
    /// A setting is set by an environment variable, so it can't be changed here.
    #[error("set by the environment variable {0}")]
    SetByEnvironment(String),
    /// The settings file or the environment holds a value that doesn't fit.
    #[error("invalid settings: {0}")]
    Settings(String),
}

/// Crate result alias.
pub type Result<T, E = Error> = std::result::Result<T, E>;
