//! Keeping the last fetched catalogue in a directory, and loading the catalogue to use.

use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::catalog::Catalog;
use crate::error::{Error, Result};

/// The file the last fetched catalogue is kept in, inside the cache directory.
pub const CACHE_FILE: &str = "models-catalog.json.gz";

impl Catalog {
    /// The catalogue to use: the embedded one, with the cached fetch merged over it when there is one. It never touches
    /// the network. `cache_dir` may be `None` to ignore the cache. A missing or damaged cache is ignored, not an error:
    /// the embedded catalogue stands.
    ///
    /// # Errors
    ///
    /// [`Error::Embedded`] if the snapshot built into the crate cannot be read (a defect of the build).
    pub fn load(cache_dir: Option<&Path>) -> Result<Self> {
        let trusted = Self::embedded()?;
        let cached = cache_dir
            .and_then(|dir| fs::read(dir.join(CACHE_FILE)).ok())
            .and_then(|data| Self::from_snapshot(&data, "cache").ok());
        Ok(match cached {
            Some(cached) => Self::merge(trusted, &cached),
            None => trusted.clone(),
        })
    }

    /// Keeps the catalogue in `cache_dir` for [`Catalog::load`], creating the directory. The write is atomic: a temporary
    /// file, then a rename, so a crash never leaves a half-written cache.
    ///
    /// # Errors
    ///
    /// [`Error::Keep`] if the directory or file cannot be written; a serialisation error from [`Catalog::encode`].
    pub fn keep(&self, cache_dir: &Path) -> Result<()> {
        let data = self.encode()?;
        fs::create_dir_all(cache_dir).map_err(Error::Keep)?;
        let temporary = cache_dir.join(format!("{CACHE_FILE}.{}.tmp", std::process::id()));
        fs::write(&temporary, data).map_err(Error::Keep)?;
        fs::rename(&temporary, cache_dir.join(CACHE_FILE)).map_err(|error| {
            let _ = fs::remove_file(&temporary);
            Error::Keep(error)
        })
    }
}

/// How long ago the cache was written, and `None` when there is none.
#[must_use]
pub fn cache_age(cache_dir: &Path) -> Option<Duration> {
    fs::metadata(cache_dir.join(CACHE_FILE))
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
}
