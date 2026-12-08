//! Constants from `sabnzbd/constants.py` that the option defaults refer to.

/// Newest `__version__` this crate understands (and writes).
pub const CONFIG_VERSION: i64 = 19;
/// Value of `misc.config_conversion_version` after all migrations ran.
pub const CONFIG_CONVERSION_VERSION: i64 = 6;
/// Default config file name.
pub const DEF_INI_FILE: &str = "sabnzbd.ini";

pub(crate) const DEF_HOST: &str = "127.0.0.1";
pub(crate) const DEF_PORT: i64 = 8080;
pub(crate) const DEF_STD_WEB_COLOR: &str = "Auto";
pub(crate) const DEF_HTTPS_CERT_FILE: &str = "server.cert";
pub(crate) const DEF_HTTPS_KEY_FILE: &str = "server.key";
pub(crate) const DEF_DOWNLOAD_DIR: &str = "Downloads/incomplete";
pub(crate) const DEF_DOWNLOAD_FREE: &str = "500M";
pub(crate) const DEF_COMPLETE_DIR: &str = "Downloads/complete";
pub(crate) const DEF_NZBBACK_DIR: &str = "";
pub(crate) const DEF_ADMIN_DIR: &str = "admin";
pub(crate) const DEF_SCANRATE: i64 = 5;
pub(crate) const DEF_FOLDER_MAX: i64 = 246;
pub(crate) const DEF_SORTER_RENAME_SIZE: &str = "50M";
pub(crate) const DEF_PIPELINING_REQUESTS: i64 = 2;
