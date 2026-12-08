//! How services see the configuration.
//!
//! Services read the live [`Config`] on every tick so changes made through the API take effect
//! without a restart. [`ConfigSource`] hides where it comes from: a real
//! [`ConfigStore`] in the daemon, a [`ConfigCell`] in tests.

use std::fmt;
use std::sync::{Arc, RwLock};

use fenzbd_config::{Config, ConfigStore};

/// Cheap, cloneable accessor for the current configuration snapshot.
#[derive(Clone)]
pub struct ConfigSource(Arc<dyn Fn() -> Arc<Config> + Send + Sync>);

impl fmt::Debug for ConfigSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ConfigSource")
    }
}

impl ConfigSource {
    /// From any closure returning the current snapshot.
    pub fn new(f: impl Fn() -> Arc<Config> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    /// A source that never changes.
    pub fn fixed(config: Config) -> Self {
        let cfg = Arc::new(config);
        Self::new(move || Arc::clone(&cfg))
    }

    /// Follow a [`ConfigStore`].
    pub fn from_store(store: Arc<ConfigStore>) -> Self {
        Self::new(move || store.get())
    }

    /// The current snapshot.
    pub fn get(&self) -> Arc<Config> {
        (self.0)()
    }
}

/// A mutable configuration holder, mostly for tests and embedding.
#[derive(Debug, Clone)]
pub struct ConfigCell(Arc<RwLock<Arc<Config>>>);

impl ConfigCell {
    /// Hold `config`.
    pub fn new(config: Config) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(config))))
    }

    /// Replace the held configuration.
    pub fn set(&self, config: Config) {
        if let Ok(mut g) = self.0.write() {
            *g = Arc::new(config);
        }
    }

    /// Modify the held configuration in place.
    pub fn update(&self, f: impl FnOnce(&mut Config)) {
        if let Ok(mut g) = self.0.write() {
            let mut c = (**g).clone();
            f(&mut c);
            *g = Arc::new(c);
        }
    }

    /// The current snapshot.
    pub fn get(&self) -> Arc<Config> {
        self.0
            .read()
            .map_or_else(|_| Arc::default(), |g| Arc::clone(&g))
    }

    /// A [`ConfigSource`] reading this cell.
    pub fn source(&self) -> ConfigSource {
        let cell = self.clone();
        ConfigSource::new(move || cell.get())
    }
}
