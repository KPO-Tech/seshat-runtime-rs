//! The host's settings: one versioned JSON file, values by key.
//!
//! The file is `{"version": 1, "values": {...}}`, written through a temporary file and a rename. A file that cannot be
//! read is an error and is never overwritten: a person's settings are not replaced by defaults because of a typo.
//! Secrets do not belong here (14.7b keeps them elsewhere).

use std::path::PathBuf;
use std::sync::Mutex;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::util::{storage, write_atomic};

/// The version this code writes; a file with a newer one is refused.
const VERSION: u64 = 1;

/// Settings kept in a file.
#[derive(Debug)]
pub struct SettingsStore {
    file: PathBuf,
    lock: Mutex<()>,
}

impl SettingsStore {
    /// Settings kept in `file` (created on the first `set`).
    #[must_use]
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self {
            file: file.into(),
            lock: Mutex::new(()),
        }
    }

    /// The value of `key`, or `None` when it was never set.
    ///
    /// # Errors
    /// The file cannot be read or is not valid, or the value is not a `T`.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> seshat_core_types::Result<Option<T>> {
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match self.read()?.remove(key) {
            None => Ok(None),
            Some(value) => serde_json::from_value(value)
                .map(Some)
                .map_err(|e| storage(format!("the setting `{key}` has an unexpected shape"), e)),
        }
    }

    /// Sets `key` to `value`.
    ///
    /// # Errors
    /// The file cannot be read, is not valid or cannot be written, or the value cannot be encoded.
    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> seshat_core_types::Result<()> {
        let value =
            serde_json::to_value(value).map_err(|e| storage(format!("the setting `{key}` cannot be encoded"), e))?;
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut values = self.read()?;
        values.insert(key.to_owned(), value);
        self.write(&values)
    }

    /// Forgets `key`; `false` when it was not set.
    ///
    /// # Errors
    /// The file cannot be read, is not valid or cannot be written.
    pub fn remove(&self, key: &str) -> seshat_core_types::Result<bool> {
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut values = self.read()?;
        if values.remove(key).is_none() {
            return Ok(false);
        }
        self.write(&values)?;
        Ok(true)
    }

    /// Every key that is set, sorted.
    ///
    /// # Errors
    /// The file cannot be read or is not valid.
    pub fn keys(&self) -> seshat_core_types::Result<Vec<String>> {
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // Sorted: whether a JSON map keeps its insertion order depends on which crates the build brings in.
        let mut keys: Vec<String> = self.read()?.keys().cloned().collect();
        keys.sort();
        Ok(keys)
    }

    fn read(&self) -> seshat_core_types::Result<Map<String, Value>> {
        let text = match std::fs::read_to_string(&self.file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(e) => return Err(storage(format!("`{}` could not be read", self.file.display()), e)),
        };
        let mut document: Map<String, Value> = serde_json::from_str(&text)
            .map_err(|e| storage(format!("`{}` is not a settings file", self.file.display()), e))?;
        let version = document.get("version").and_then(Value::as_u64).unwrap_or(0);
        if version > VERSION {
            return Err(crate::util::invalid(format!(
                "`{}` was written by a newer version (settings version {version}, this one reads {VERSION})",
                self.file.display()
            )));
        }
        match document.remove("values") {
            Some(Value::Object(values)) => Ok(values),
            // An empty document holds nothing; one with other keys is not ours (hand-written, another program's) and
            // was read as empty, then overwritten at the next write (14.21a): refused instead, so nothing is lost.
            None if document.keys().all(|key| key == "version") => Ok(Map::new()),
            None => Err(crate::util::invalid(format!(
                "`{}` is not a settings file of this app: it has no `values` object",
                self.file.display()
            ))),
            Some(_) => Err(crate::util::invalid(format!(
                "`{}` has no `values` object",
                self.file.display()
            ))),
        }
    }

    fn write(&self, values: &Map<String, Value>) -> seshat_core_types::Result<()> {
        let document = json!({"version": VERSION, "values": values});
        let bytes =
            serde_json::to_vec_pretty(&document).map_err(|e| storage("the settings could not be encoded", e))?;
        write_atomic(&self.file, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::SettingsStore;

    #[test]
    fn a_file_that_is_not_ours_is_refused_and_left_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let store = SettingsStore::new(&file);
        assert_eq!(store.get::<String>("theme").unwrap(), None, "no file: nothing set");
        store.set("theme", &"dark").unwrap();
        assert_eq!(store.get::<String>("theme").unwrap().as_deref(), Some("dark"));

        // 14.21a: a JSON object without `values` was read as empty and overwritten at the next write.
        let foreign = r#"{"providers": [{"id": "zai"}], "default_model": "glm"}"#;
        std::fs::write(&file, foreign).unwrap();
        assert!(store.get::<String>("theme").is_err());
        assert!(store.set("theme", &"light").is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), foreign, "nothing lost");

        std::fs::write(&file, r#"{"version": 1}"#).unwrap();
        assert_eq!(
            store.get::<String>("theme").unwrap(),
            None,
            "only a version: empty, as before"
        );
    }
}
