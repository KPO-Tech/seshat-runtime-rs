//! The places the person allowed for good (27.3): "Always for this folder" on the card of a place outside the working
//! folder. Kept in the data folder, listed in the settings and taken back there.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use seshat_core_types::{Error, ErrorKind};

/// One place allowed for good.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AlwaysPlace {
    /// The folder or file, as it really is (links resolved).
    pub path: PathBuf,
    /// Whether it may be changed too; else it is only read.
    pub write: bool,
}

/// The places allowed for good, in a file of the data folder.
#[derive(Debug)]
pub(crate) struct AlwaysPlaces {
    file: PathBuf,
    places: Mutex<Vec<AlwaysPlace>>,
}

impl AlwaysPlaces {
    /// Reads `file`; one that is missing or cannot be read holds no place (nothing is allowed that was not written down).
    pub(crate) fn open(file: PathBuf) -> Self {
        let places = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            file,
            places: Mutex::new(places),
        }
    }

    /// A store that keeps nothing on disk's account: tests and sessions with no data folder.
    #[cfg(test)]
    pub(crate) fn in_memory() -> Self {
        Self {
            file: PathBuf::new(),
            places: Mutex::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<AlwaysPlace>> {
        // Only whole-list swaps and pushes happen under the lock.
        self.places.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The places, in the order they were allowed.
    pub(crate) fn list(&self) -> Vec<AlwaysPlace> {
        self.lock().clone()
    }

    /// Whether a place allowed for good holds `path` for this use: reading is covered by either kind, changing only by
    /// one allowed to change.
    pub(crate) fn covers(&self, path: &Path, write: bool) -> bool {
        self.lock()
            .iter()
            .any(|place| path.starts_with(&place.path) && (place.write || !write))
    }

    /// Allows `path` for good (and for changing too if `write`). A place already held is widened, never narrowed.
    ///
    /// # Errors
    ///
    /// The list cannot be written.
    pub(crate) fn add(&self, path: &Path, write: bool) -> seshat_core_types::Result<()> {
        let mut places = self.lock();
        let mut next = places.clone();
        match next.iter_mut().find(|place| place.path == path) {
            Some(held) => held.write |= write,
            None => next.push(AlwaysPlace {
                path: path.to_path_buf(),
                write,
            }),
        }
        self.save(&next)?;
        *places = next;
        Ok(())
    }

    /// Takes back the place at `path`. Whether there was one.
    ///
    /// # Errors
    ///
    /// The list cannot be written.
    pub(crate) fn forget(&self, path: &Path) -> seshat_core_types::Result<bool> {
        let mut places = self.lock();
        let next: Vec<AlwaysPlace> = places.iter().filter(|place| place.path != path).cloned().collect();
        if next.len() == places.len() {
            return Ok(false);
        }
        self.save(&next)?;
        *places = next;
        Ok(true)
    }

    fn save(&self, places: &[AlwaysPlace]) -> seshat_core_types::Result<()> {
        if self.file.as_os_str().is_empty() {
            return Ok(());
        }
        let text =
            serde_json::to_vec_pretty(places).map_err(|error| Error::new(ErrorKind::Storage, error.to_string()))?;
        let temporary = self.file.with_extension("json.tmp");
        std::fs::write(&temporary, text)
            .and_then(|()| std::fs::rename(&temporary, &self.file))
            .map_err(|error| {
                Error::new(
                    ErrorKind::Storage,
                    format!("the allowed places could not be saved: {error}"),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_allowed_for_good_covers_what_is_under_it_and_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("places-always.json");
        let store = AlwaysPlaces::open(file.clone());
        let folder = dir.path().join("shared");
        store.add(&folder, false).unwrap();
        assert!(store.covers(&folder.join("a/b.txt"), false));
        assert!(!store.covers(&folder.join("a/b.txt"), true), "read only: no change");
        assert!(
            !store.covers(&dir.path().join("shared-other"), false),
            "a name that starts alike is not under it"
        );
        store.add(&folder, true).unwrap();
        assert!(store.covers(&folder.join("a"), true), "widened");
        store.add(&folder, false).unwrap();
        assert!(store.covers(&folder.join("a"), true), "never narrowed");

        let reopened = AlwaysPlaces::open(file);
        assert_eq!(
            reopened.list(),
            vec![AlwaysPlace {
                path: folder.clone(),
                write: true
            }]
        );
        assert!(reopened.forget(&folder).unwrap());
        assert!(!reopened.forget(&folder).unwrap());
        assert!(!reopened.covers(&folder, false));
        assert!(
            AlwaysPlaces::open(dir.path().join("places-always.json"))
                .list()
                .is_empty(),
            "taken back for good"
        );
    }

    #[test]
    fn an_unreadable_file_allows_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("places-always.json");
        std::fs::write(&file, "not json").unwrap();
        assert!(AlwaysPlaces::open(file).list().is_empty());
    }
}
