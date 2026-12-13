//! Secrets: the API keys a person types into the app.
//!
//! They sit behind a trait so a keychain can replace the file (the native bridge of 14.9) without a change in the
//! host. The local implementation is a private JSON file, apart from the settings: a settings file is shown, copied
//! and attached to bug reports, a secrets file must not be.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::util::{storage, write_atomic_private};

/// A place that keeps secrets by name.
pub trait Secrets: Send + Sync {
    /// The secret `name`, if there is one.
    ///
    /// # Errors
    /// The place cannot be read.
    fn get(&self, name: &str) -> seshat_core_types::Result<Option<String>>;

    /// Keeps `value` as `name`, replacing what was there.
    ///
    /// # Errors
    /// The place cannot be written.
    fn set(&self, name: &str, value: &str) -> seshat_core_types::Result<()>;

    /// Forgets `name`; `false` when there was none.
    ///
    /// # Errors
    /// The place cannot be written.
    fn delete(&self, name: &str) -> seshat_core_types::Result<bool>;
}

/// The file of the data folder that holds the key a program seals secrets with before keeping them where commands
/// can read, such as a system's credential store. The host refuses it to commands and to the file tools.
pub const SEALING_KEY_FILE: &str = "secrets.key";

/// Secrets in a private file (mode 0600 on Unix; on Windows the file is in the user's own profile).
///
/// The file is plain text: the protection is the operating system's account, not encryption. That is the stated limit
/// of the local implementation.
pub struct FileSecrets {
    file: PathBuf,
    lock: Mutex<()>,
}

impl std::fmt::Debug for FileSecrets {
    /// Shows the file, never what is in it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileSecrets")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl FileSecrets {
    /// Secrets kept in `file` (created on the first `set`).
    #[must_use]
    pub fn new(file: impl Into<PathBuf>) -> Self {
        Self {
            file: file.into(),
            lock: Mutex::new(()),
        }
    }

    fn read(&self) -> seshat_core_types::Result<BTreeMap<String, String>> {
        match std::fs::read_to_string(&self.file) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| storage(format!("`{}` is not a secrets file", self.file.display()), e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(storage(format!("`{}` could not be read", self.file.display()), e)),
        }
    }

    fn write(&self, secrets: &BTreeMap<String, String>) -> seshat_core_types::Result<()> {
        let bytes = serde_json::to_vec_pretty(secrets).map_err(|e| storage("the secrets could not be encoded", e))?;
        write_atomic_private(&self.file, &bytes)?;
        restrict(&self.file)
    }
}

/// Only the owner may read the file (Unix).
#[cfg(unix)]
fn restrict(file: &std::path::Path) -> seshat_core_types::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| storage(format!("`{}` could not be made private", file.display()), e))
}

/// On Windows a file in the user's profile is the user's own already.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn restrict(_file: &std::path::Path) -> seshat_core_types::Result<()> {
    Ok(())
}

impl Secrets for FileSecrets {
    fn get(&self, name: &str) -> seshat_core_types::Result<Option<String>> {
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(self.read()?.remove(name))
    }

    fn set(&self, name: &str, value: &str) -> seshat_core_types::Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut secrets = self.read()?;
        secrets.insert(name.to_owned(), value.to_owned());
        self.write(&secrets)
    }

    fn delete(&self, name: &str) -> seshat_core_types::Result<bool> {
        let _guard = self.lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut secrets = self.read()?;
        if secrets.remove(name).is_none() {
            return Ok(false);
        }
        self.write(&secrets)?;
        Ok(true)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::{FileSecrets, Secrets as _};

    #[test]
    fn the_file_is_private_from_its_first_write_and_after_a_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data").join("secrets.json");
        let secrets = FileSecrets::new(&file);
        secrets.set("provider:a", "sk-1").unwrap();
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        secrets.set("provider:b", "sk-2").unwrap();
        assert_eq!(mode(&file), 0o600);
        assert_eq!(secrets.get("provider:b").unwrap().as_deref(), Some("sk-2"));
        // No temporary file is left beside it.
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
    }
}
