//! The keys a person types into Studio, kept in the system's credential store instead of a file: Windows' Credential
//! Manager (14.9f3) or, on Linux, the desktop's keyring over the Secret Service (14.23b).
//!
//! The host keeps them behind its `Secrets` trait; this gives it one over the credential store (a [`Vault`]). Each secret is a
//! generic credential: its user is the secret's name, its service the app's (with the data folder in it when the app
//! runs on another one, so a trial never touches the real keys). Windows' credential holds at most 2,560 bytes, so a
//! longer value is kept in parts (`name`, `name#1`, …), each cut between characters (KDE Wallet keeps only text). At start, the keys of an older `secrets.json` are moved in.
//!
//! Commands can read that store, so each value is sealed before it is kept ([`crate::seal`], 23.6c).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use seshat_core_types::{Error, ErrorKind};
use seshat_host::Secrets;

use crate::seal::{Key, Sealed};

/// The most one credential holds (Windows' `CRED_MAX_CREDENTIAL_BLOB_SIZE`; the other stores take as much).
const PART: usize = 2560;

/// Where the parts of a secret are kept: one place per name, holding bytes.
pub trait Vault: Send + Sync {
    /// The bytes kept as `name`, if any.
    ///
    /// # Errors
    /// The store cannot be read.
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String>;
    /// Keeps `bytes` as `name`.
    ///
    /// # Errors
    /// The store cannot be written.
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String>;
    /// Forgets `name`; `false` when there was nothing.
    ///
    /// # Errors
    /// The store cannot be written.
    fn remove(&self, name: &str) -> Result<bool, String>;
}

/// Secrets kept in a vault, a long one in parts.
pub struct CredentialSecrets<V> {
    vault: V,
    /// What the store is called in an error: `Windows' credential store`, `the desktop's keyring`.
    store: &'static str,
    lock: Mutex<()>,
}

fn failed(store: &str, what: &str, name: &str, error: &str) -> Error {
    // The error names the secret, never its value.
    Error::new(
        ErrorKind::Storage,
        format!("the key `{name}` could not be {what} in {store}: {error}"),
    )
}

/// `text` cut into pieces of at most `limit` bytes, each ending on a character (an empty text is one empty piece).
fn pieces(text: &str, limit: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while rest.len() > limit {
        let mut end = limit;
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let (piece, tail) = rest.split_at(end);
        pieces.push(piece);
        rest = tail;
    }
    pieces.push(rest);
    pieces
}

/// The name of part `index` of `name` (the first part is the name itself).
fn part(name: &str, index: usize) -> String {
    if index == 0 {
        name.to_owned()
    } else {
        format!("{name}#{index}")
    }
}

impl<V: Vault> CredentialSecrets<V> {
    /// Secrets kept in `vault`, which errors call `store`.
    pub fn new(vault: V, store: &'static str) -> Self {
        Self {
            vault,
            store,
            lock: Mutex::new(()),
        }
    }

    /// Removes the parts of `name` from `from` on, until one is missing; whether any was there.
    fn remove_from(&self, name: &str, from: usize) -> seshat_core_types::Result<bool> {
        let mut any = false;
        for index in from.. {
            if !self
                .vault
                .remove(&part(name, index))
                .map_err(|e| failed(self.store, "removed", name, &e))?
            {
                break;
            }
            any = true;
        }
        Ok(any)
    }
}

impl<V: Vault> Secrets for CredentialSecrets<V> {
    fn get(&self, name: &str) -> seshat_core_types::Result<Option<String>> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mut bytes) = self
            .vault
            .read(name)
            .map_err(|e| failed(self.store, "read", name, &e))?
        else {
            return Ok(None);
        };
        for index in 1.. {
            match self
                .vault
                .read(&part(name, index))
                .map_err(|e| failed(self.store, "read", name, &e))?
            {
                Some(more) => bytes.extend_from_slice(&more),
                None => break,
            }
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| failed(self.store, "read", name, "it is not text"))
    }

    fn set(&self, name: &str, value: &str) -> seshat_core_types::Result<()> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        // An empty value is still one part, so that it reads back as empty, not as missing.
        let parts = pieces(value, PART);
        for (index, chunk) in parts.iter().enumerate() {
            self.vault
                .write(&part(name, index), chunk.as_bytes())
                .map_err(|e| failed(self.store, "kept", name, &e))?;
        }
        // The parts a longer value left behind.
        self.remove_from(name, parts.len())?;
        Ok(())
    }

    fn delete(&self, name: &str) -> seshat_core_types::Result<bool> {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.remove_from(name, 0)
    }
}

/// Moves the keys of `file` (an older `secrets.json`) into `secrets`, each read back, then removes the file. On a
/// failure the file stays as it is: the caller keeps using it.
///
/// # Errors
/// A key could not be moved, or the file could not be read or removed.
pub fn move_file_into(file: &Path, secrets: &dyn Secrets) -> Result<usize, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(format!("`{}` could not be read: {e}", file.display())),
    };
    let keys: BTreeMap<String, String> =
        serde_json::from_str(&text).map_err(|_| format!("`{}` is not a secrets file", file.display()))?;
    for (name, value) in &keys {
        secrets.set(name, value).map_err(|e| e.to_string())?;
        if secrets.get(name).map_err(|e| e.to_string())?.as_deref() != Some(value.as_str()) {
            return Err(format!(
                "the key `{name}` did not read back the same from the credential store"
            ));
        }
    }
    std::fs::remove_file(file).map_err(|e| format!("`{}` could not be removed: {e}", file.display()))?;
    Ok(keys.len())
}

/// What Windows' credential store is called in an error.
#[cfg(windows)]
pub const STORE_NAME: &str = "Windows' credential store";

/// What the desktop's keyring is called in an error.
#[cfg(target_os = "linux")]
pub const STORE_NAME: &str = "the desktop's keyring";

/// Windows' Credential Manager, through the `keyring` project's own store.
#[cfg(windows)]
pub struct WindowsVault {
    store: std::sync::Arc<windows_native_keyring_store::Store>,
    service: String,
}

#[cfg(windows)]
impl WindowsVault {
    /// The credentials of `service`.
    ///
    /// # Errors
    /// The store cannot be opened.
    pub fn new(service: String) -> Result<Self, String> {
        let store = windows_native_keyring_store::Store::new().map_err(|e| e.to_string())?;
        Ok(Self { store, service })
    }

    fn entry(&self, name: &str) -> Result<keyring_core::Entry, String> {
        use keyring_core::api::CredentialStoreApi;
        self.store.build(&self.service, name, None).map_err(|e| e.to_string())
    }
}

#[cfg(windows)]
impl Vault for WindowsVault {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        match self.entry(name)?.get_secret() {
            Ok(bytes) => Ok(Some(bytes)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.entry(name)?.set_secret(bytes).map_err(|e| e.to_string())
    }

    fn remove(&self, name: &str) -> Result<bool, String> {
        match self.entry(name)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring_core::Error::NoEntry) => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The desktop's keyring (GNOME Keyring, `KWallet`, ...) over the Secret Service's D-Bus API, through the `keyring`
/// project's own store.
#[cfg(target_os = "linux")]
pub struct SecretServiceVault {
    store: std::sync::Arc<zbus_secret_service_keyring_store::Store>,
    service: String,
}

#[cfg(target_os = "linux")]
impl SecretServiceVault {
    /// The items of `service`.
    ///
    /// # Errors
    /// No Secret Service can be reached (no session bus, no keyring daemon).
    pub fn new(service: String) -> Result<Self, String> {
        let store = zbus_secret_service_keyring_store::Store::new().map_err(|e| e.to_string())?;
        Ok(Self { store, service })
    }

    fn entry(&self, name: &str) -> Result<keyring_core::Entry, String> {
        use keyring_core::api::CredentialStoreApi;
        self.store.build(&self.service, name, None).map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "linux")]
impl Vault for SecretServiceVault {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        match self.entry(name)?.get_secret() {
            Ok(bytes) => Ok(Some(bytes)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.entry(name)?.set_secret(bytes).map_err(|e| e.to_string())
    }

    fn remove(&self, name: &str) -> Result<bool, String> {
        match self.entry(name)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring_core::Error::NoEntry) => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Whether `vault` really keeps a secret: one is written, read back and removed. A keyring that opens but cannot be
/// written (locked with no way to ask, no default collection as under WSL) is found out here, once, instead of at the
/// first key a person types.
///
/// # Errors
/// The vault cannot keep it, in the vault's words.
pub fn probe(vault: &dyn Vault) -> Result<(), String> {
    const NAME: &str = "seshat-probe";
    vault.write(NAME, b"probe")?;
    let read = vault.read(NAME);
    vault.remove(NAME)?;
    match read? {
        Some(bytes) if bytes == b"probe" => Ok(()),
        _ => Err("a test secret did not read back".to_owned()),
    }
}

/// The service the app's credentials are kept under: its own, or one naming the data folder it was pointed at.
#[must_use]
pub fn service(app_name: &str, other_data_dir: Option<&Path>) -> String {
    match other_data_dir {
        Some(dir) => format!("{app_name} ({})", dir.display()),
        None => app_name.to_owned(),
    }
}

/// The secrets of `data_dir` kept in `place`, sealed. Those `place` kept before the folder had a sealing key are sealed
/// now, from the `names` the host may keep; what could not be comes back as the second value, and the next start goes
/// on with it.
///
/// # Errors
/// There is no key to seal with.
pub fn sealed<S: Secrets>(
    place: S,
    data_dir: &Path,
    names: impl FnOnce() -> seshat_core_types::Result<Vec<String>>,
) -> Result<(Sealed<S>, Option<String>), String> {
    let mut key = Key::of(data_dir)?;
    let secrets = Sealed::new(place, &key)?;
    if !key.is_pending() {
        return Ok((secrets, None));
    }
    // Reading one that is not sealed yet seals it.
    let all = names()
        .and_then(|names| names.iter().try_for_each(|name| secrets.get(name).map(drop)))
        .map_err(|error| error.to_string())
        .and_then(|()| key.put_in_place(data_dir));
    match all {
        Ok(()) => {
            secrets.refuse_old();
            Ok((secrets, None))
        }
        Err(error) => Ok((
            secrets,
            Some(format!(
                "not every key kept before is sealed yet, the next start goes on: {error}"
            )),
        )),
    }
}

/// Keeps the host's keys, sealed, in the system's credential store, those of an older `secrets.json` moved in first. `app` is the service
/// the credentials are kept under (the shell names it for the app's own data folder); without one the service names `data_dir`, so a
/// trial on another folder never touches the real keys. When the store cannot be opened or kept to, or a key cannot be moved, the file
/// stays and serves this run, and what went wrong comes back as the second value (never a key).
#[must_use]
pub fn use_credential_store(
    host: seshat_host::Host,
    app: Option<&str>,
    data_dir: &Path,
) -> (seshat_host::Host, Option<String>) {
    use std::sync::Arc;
    #[cfg(windows)]
    type PlatformVault = WindowsVault;
    #[cfg(target_os = "linux")]
    type PlatformVault = SecretServiceVault;

    let service = match app {
        Some(name) => service(name, None),
        None => service("seshat-rs", Some(data_dir)),
    };
    let vault = match PlatformVault::new(service) {
        Ok(vault) => vault,
        Err(error) => {
            return (
                host,
                Some(format!(
                    "{STORE_NAME} could not be opened, the keys stay in secrets.json: {error}"
                )),
            );
        }
    };
    // A keyring can open and still refuse to keep anything (locked, or with no default collection): found out here.
    if let Err(error) = probe(&vault) {
        return (
            host,
            Some(format!(
                "{STORE_NAME} does not keep keys, they stay in secrets.json: {error}"
            )),
        );
    }
    let store = CredentialSecrets::new(vault, STORE_NAME);
    let (secrets, unsealed) = match sealed(store, data_dir, || host.secret_names()) {
        Ok(sealed) => sealed,
        Err(error) => {
            return (
                host,
                Some(format!("the keys cannot be sealed, they stay in secrets.json: {error}")),
            );
        }
    };
    let secrets = Arc::new(secrets);
    match move_file_into(&data_dir.join("secrets.json"), secrets.as_ref()) {
        Ok(_) => (host.with_secrets(secrets), unsealed),
        Err(error) => (host, Some(format!("the keys stay in secrets.json: {error}"))),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use seshat_host::Secrets;

    use super::{CredentialSecrets, PART, Vault, move_file_into, pieces, probe, sealed, service};

    /// A vault in memory.
    #[derive(Default)]
    struct Memory(Mutex<HashMap<String, Vec<u8>>>);

    impl Vault for Arc<Memory> {
        fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
            self.as_ref().read(name)
        }
        fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
            self.as_ref().write(name, bytes)
        }
        fn remove(&self, name: &str) -> Result<bool, String> {
            self.as_ref().remove(name)
        }
    }

    impl Vault for Memory {
        fn read(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self.0.lock().unwrap().get(name).cloned())
        }
        fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
            assert!(bytes.len() <= PART, "a part over the limit");
            self.0.lock().unwrap().insert(name.to_owned(), bytes.to_vec());
            Ok(())
        }
        fn remove(&self, name: &str) -> Result<bool, String> {
            Ok(self.0.lock().unwrap().remove(name).is_some())
        }
    }

    fn names(secrets: &CredentialSecrets<Memory>) -> Vec<String> {
        let mut names: Vec<String> = secrets.vault.0.lock().unwrap().keys().cloned().collect();
        names.sort();
        names
    }

    #[test]
    fn the_keys_kept_before_are_sealed_once_and_a_value_planted_later_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(Memory::default());
        // As an earlier version kept them, one in two parts.
        let long = "y".repeat(PART + 7);
        let before = CredentialSecrets::new(Arc::clone(&vault), "memory");
        before.set("provider:a", "sk-before").unwrap();
        before.set("mcp:server", &long).unwrap();
        let names = || Ok(["provider:a", "mcp:server", "github:account"].map(str::to_owned).into());
        let (secrets, problem) =
            sealed(CredentialSecrets::new(Arc::clone(&vault), "memory"), dir.path(), names).unwrap();
        assert_eq!(problem, None);
        assert!(dir.path().join("secrets.key").is_file());
        for kept in vault.0.lock().unwrap().values() {
            let kept = String::from_utf8_lossy(kept);
            assert!(!kept.contains("sk-before") && !kept.contains("yyyy"), "{kept}");
        }
        assert_eq!(secrets.get("provider:a").unwrap().as_deref(), Some("sk-before"));
        assert_eq!(secrets.get("mcp:server").unwrap().as_deref(), Some(long.as_str()));

        // The next start: nothing is taken in clear, whether or not it was named before.
        before.set("github:account", "theirs").unwrap();
        let (secrets, problem) = sealed(CredentialSecrets::new(vault, "memory"), dir.path(), || {
            panic!("the names are not asked again")
        })
        .unwrap();
        assert_eq!(problem, None);
        assert_eq!(secrets.get("github:account").unwrap(), None);
        assert_eq!(secrets.get("provider:a").unwrap().as_deref(), Some("sk-before"));
    }

    #[test]
    fn a_key_is_kept_read_back_and_forgotten() {
        let secrets = CredentialSecrets::new(Memory::default(), "memory");
        assert_eq!(secrets.get("provider:openai").unwrap(), None);
        secrets.set("provider:openai", "sk-é").unwrap();
        assert_eq!(secrets.get("provider:openai").unwrap().as_deref(), Some("sk-é"));
        assert!(secrets.delete("provider:openai").unwrap());
        assert!(!secrets.delete("provider:openai").unwrap());
        assert_eq!(secrets.get("provider:openai").unwrap(), None);
    }

    #[test]
    fn an_empty_value_reads_back_empty() {
        let secrets = CredentialSecrets::new(Memory::default(), "memory");
        secrets.set("k", "").unwrap();
        assert_eq!(secrets.get("k").unwrap().as_deref(), Some(""));
    }

    #[test]
    fn a_long_value_is_kept_in_parts_and_a_shorter_one_removes_the_rest() {
        let secrets = CredentialSecrets::new(Memory::default(), "memory");
        let long = "x".repeat(PART * 2 + 10);
        secrets.set("mcp:server", &long).unwrap();
        assert_eq!(names(&secrets), ["mcp:server", "mcp:server#1", "mcp:server#2"]);
        assert_eq!(secrets.get("mcp:server").unwrap().as_deref(), Some(long.as_str()));

        secrets.set("mcp:server", "short").unwrap();
        assert_eq!(names(&secrets), ["mcp:server"]);
        assert_eq!(secrets.get("mcp:server").unwrap().as_deref(), Some("short"));

        secrets.set("mcp:server", &long).unwrap();
        assert!(secrets.delete("mcp:server").unwrap());
        assert!(names(&secrets).is_empty());
    }

    #[test]
    fn the_keys_of_the_old_file_are_moved_in_and_the_file_removed() {
        let dir = std::env::temp_dir().join(format!("seshat-keychain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("secrets.json");
        std::fs::write(&file, r#"{"provider:openai":"sk-1","search:tavily":"tv-2"}"#).unwrap();
        let secrets = CredentialSecrets::new(Memory::default(), "memory");
        assert_eq!(move_file_into(&file, &secrets), Ok(2));
        assert!(!file.exists());
        assert_eq!(secrets.get("provider:openai").unwrap().as_deref(), Some("sk-1"));
        assert_eq!(secrets.get("search:tavily").unwrap().as_deref(), Some("tv-2"));
        // Nothing to move the next time.
        assert_eq!(move_file_into(&file, &secrets), Ok(0));

        // A file that is not a secrets file stays where it is.
        std::fs::write(&file, "not json").unwrap();
        assert!(move_file_into(&file, &secrets).is_err());
        assert!(file.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_trial_on_another_data_folder_has_its_own_service() {
        assert_eq!(service("Seshat Studio", None), "Seshat Studio");
        assert_eq!(
            service("Seshat Studio", Some(std::path::Path::new("C:/trial"))),
            "Seshat Studio (C:/trial)"
        );
    }

    #[test]
    fn a_long_text_is_cut_between_characters() {
        // `é` is two bytes: a cut at an odd byte would split it.
        let text = "é".repeat(PART);
        let parts = pieces(&text, PART);
        assert!(parts.iter().all(|piece| piece.len() <= PART));
        assert_eq!(parts.concat(), text);
        assert_eq!(pieces("", PART), [""]);

        let secrets = CredentialSecrets::new(Memory::default(), "memory");
        secrets.set("k", &text).unwrap();
        assert_eq!(secrets.get("k").unwrap().as_deref(), Some(text.as_str()));
    }

    #[test]
    fn an_error_names_the_store_and_the_key_but_not_the_value() {
        struct Broken;
        impl Vault for Broken {
            fn read(&self, _: &str) -> Result<Option<Vec<u8>>, String> {
                Err("locked".to_owned())
            }
            fn write(&self, _: &str, _: &[u8]) -> Result<(), String> {
                Err("locked".to_owned())
            }
            fn remove(&self, _: &str) -> Result<bool, String> {
                Err("locked".to_owned())
            }
        }
        let secrets = CredentialSecrets::new(Broken, "the desktop's keyring");
        let message = secrets.set("provider:openai", "sk-secret").unwrap_err().to_string();
        assert!(
            message.contains("the desktop's keyring") && message.contains("provider:openai"),
            "{message}"
        );
        assert!(
            !message.contains("sk-secret") && !message.contains("Windows"),
            "{message}"
        );
        assert!(probe(&Broken).is_err());
    }

    #[test]
    fn a_vault_that_keeps_secrets_passes_the_probe_and_keeps_nothing_of_it() {
        let vault = Memory::default();
        assert_eq!(probe(&vault), Ok(()));
        assert!(vault.0.lock().unwrap().is_empty());
    }

    /// The desktop's real keyring, only when asked for (`SESHAT_LIVE_TESTS=1`, a session bus and an unlocked keyring).
    #[cfg(target_os = "linux")]
    #[test]
    fn the_desktop_keyring_keeps_a_key_across_two_connections() {
        if std::env::var_os("SESHAT_LIVE_TESTS").is_none_or(|v| v != "1") {
            return;
        }
        let service = format!("seshat-test-{}", std::process::id());
        let first = CredentialSecrets::new(
            super::SecretServiceVault::new(service.clone()).expect("a Secret Service"),
            super::STORE_NAME,
        );
        first.set("provider:test", "sk-é").unwrap();
        let second = CredentialSecrets::new(super::SecretServiceVault::new(service).unwrap(), super::STORE_NAME);
        assert_eq!(second.get("provider:test").unwrap().as_deref(), Some("sk-é"));
        assert!(second.delete("provider:test").unwrap());
    }
}
