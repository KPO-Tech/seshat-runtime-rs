//! Secrets sealed before they are kept (23.6c). Commands can read the system's credential store (measured on
//! Windows), so what is kept there is made useless to them.
//!
//! Each value is encrypted with ChaCha20-Poly1305 under a key kept in a file the host refuses to commands and to the
//! file tools, with the secret's name bound to it: a value written by another program, or moved under another name,
//! does not open, and is ignored. Another program can still remove one.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom as _, SystemRandom};
use seshat_core_types::{Error, ErrorKind};
use seshat_host::{SEALING_KEY_FILE, Secrets};

/// What a sealed value starts with; the rest is the nonce, the text sealed and its tag, in hexadecimal.
const SEALED: &str = "seshat-sealed-1:";

/// The bytes of a sealing key.
const KEY_BYTES: usize = 32;

/// The sealing key of a data folder.
pub struct Key {
    bytes: [u8; KEY_BYTES],
    /// Where it is while the values kept before it are not all sealed; nothing once it is in place.
    pending: Option<PathBuf>,
}

impl Key {
    /// The key of `data_dir`, made if it has none. A new one is not in place until [`Key::put_in_place`]: until then
    /// a later start finds it again, and goes on sealing.
    ///
    /// # Errors
    /// The file cannot be read or written, or does not hold a key.
    pub fn of(data_dir: &Path) -> Result<Self, String> {
        let place = data_dir.join(SEALING_KEY_FILE);
        if let Some(bytes) = read(&place)? {
            return Ok(Self { bytes, pending: None });
        }
        let pending = data_dir.join(format!("{SEALING_KEY_FILE}.new"));
        if let Some(bytes) = read(&pending)? {
            return Ok(Self {
                bytes,
                pending: Some(pending),
            });
        }
        let mut bytes = [0; KEY_BYTES];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| "the system gave no random bytes".to_owned())?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
            .open(&pending)
            .and_then(|mut file| file.write_all(&bytes).and_then(|()| file.sync_all()))
            .map_err(|e| format!("`{}` could not be written: {e}", pending.display()))?;
        Ok(Self {
            bytes,
            pending: Some(pending),
        })
    }

    /// Whether the values kept before this key are still to be sealed.
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Puts a new key in its place: from now on, only sealed values are taken.
    ///
    /// # Errors
    /// The file cannot be renamed.
    pub fn put_in_place(&mut self, data_dir: &Path) -> Result<(), String> {
        if let Some(pending) = &self.pending {
            std::fs::rename(pending, data_dir.join(SEALING_KEY_FILE))
                .map_err(|e| format!("`{}` could not be put in place: {e}", pending.display()))?;
            self.pending = None;
        }
        Ok(())
    }
}

fn read(file: &Path) -> Result<Option<[u8; KEY_BYTES]>, String> {
    match std::fs::read(file) {
        Ok(bytes) => <[u8; KEY_BYTES]>::try_from(bytes)
            .map(Some)
            .map_err(|_| format!("`{}` does not hold a key", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("`{}` could not be read: {e}", file.display())),
    }
}

/// Secrets sealed before `S` keeps them.
pub struct Sealed<S> {
    inner: S,
    key: LessSafeKey,
    random: SystemRandom,
    /// Whether a value kept before sealing is still taken, and sealed.
    old: AtomicBool,
    /// The names already said to be ignored, so each is said once.
    ignored: Mutex<BTreeSet<String>>,
}

impl<S: Secrets> Sealed<S> {
    /// `inner` holding values sealed with `key`. While the key is pending, a value that is not sealed is taken as it
    /// is, and sealed when it is read ([`Sealed::refuse_old`]).
    ///
    /// # Errors
    /// The library refuses the key.
    pub fn new(inner: S, key: &Key) -> Result<Self, String> {
        let unbound =
            UnboundKey::new(&CHACHA20_POLY1305, &key.bytes).map_err(|_| "the sealing key was refused".to_owned())?;
        Ok(Self {
            inner,
            key: LessSafeKey::new(unbound),
            random: SystemRandom::new(),
            old: AtomicBool::new(key.is_pending()),
            ignored: Mutex::default(),
        })
    }

    /// From now on, a value that is not sealed is ignored.
    pub fn refuse_old(&self) {
        self.old.store(false, Ordering::SeqCst);
    }

    fn seal(&self, name: &str, value: &str) -> seshat_core_types::Result<String> {
        let failed = || Error::new(ErrorKind::Storage, format!("the key `{name}` could not be sealed"));
        let mut nonce = [0; NONCE_LEN];
        self.random.fill(&mut nonce).map_err(|_| failed())?;
        let mut text = value.as_bytes().to_vec();
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(name.as_bytes()),
                &mut text,
            )
            .map_err(|_| failed())?;
        let mut sealed = String::with_capacity(SEALED.len() + 2 * (nonce.len() + text.len()));
        sealed.push_str(SEALED);
        for byte in nonce.iter().chain(&text) {
            // Writing to a `String` cannot fail.
            let _ = write!(sealed, "{byte:02x}");
        }
        Ok(sealed)
    }

    /// The value sealed as `sealed` (without its prefix) under `name`, if it opens.
    fn open(&self, name: &str, sealed: &str) -> Option<String> {
        let digits = sealed.as_bytes();
        if !digits.len().is_multiple_of(2) {
            return None;
        }
        let digit = |byte: u8| char::from(byte).to_digit(16);
        let bytes: Option<Vec<u8>> = digits
            .chunks_exact(2)
            .map(|pair| u8::try_from(digit(pair[0])? * 16 + digit(pair[1])?).ok())
            .collect();
        let mut bytes = bytes?;
        if bytes.len() < NONCE_LEN {
            return None;
        }
        let mut text = bytes.split_off(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&bytes).ok()?;
        let length = self
            .key
            .open_in_place(nonce, Aad::from(name.as_bytes()), &mut text)
            .ok()?
            .len();
        text.truncate(length);
        String::from_utf8(text).ok()
    }

    // The error output is the program's log, which its window keeps; this library is the program's own.
    #[allow(clippy::print_stderr)]
    fn ignore(&self, name: &str) {
        let first = self
            .ignored
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name.to_owned());
        if first {
            // The program's error output, which the window keeps in its log; the value is never part of it.
            eprintln!(
                "seshat-rs: [the key `{name}` kept in the credential store was not written by this app for this data \
                 folder: it is ignored, type it again]"
            );
        }
    }
}

impl<S: Secrets> Secrets for Sealed<S> {
    fn get(&self, name: &str) -> seshat_core_types::Result<Option<String>> {
        let Some(kept) = self.inner.get(name)? else {
            return Ok(None);
        };
        let value = match kept.strip_prefix(SEALED) {
            Some(sealed) => self.open(name, sealed),
            None if self.old.load(Ordering::SeqCst) => {
                self.set(name, &kept)?;
                Some(kept)
            }
            None => None,
        };
        if value.is_none() {
            self.ignore(name);
        }
        Ok(value)
    }

    fn set(&self, name: &str, value: &str) -> seshat_core_types::Result<()> {
        self.inner.set(name, &self.seal(name, value)?)
    }

    fn delete(&self, name: &str) -> seshat_core_types::Result<bool> {
        self.inner.delete(name)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use seshat_host::Secrets;

    use super::{Key, SEALED, Sealed};

    /// A place anyone can read and write, as the credential store is to a command.
    #[derive(Clone, Default)]
    struct Open(Arc<Mutex<BTreeMap<String, String>>>);

    impl Open {
        fn raw(&self, name: &str) -> String {
            self.0.lock().unwrap().get(name).cloned().unwrap_or_default()
        }

        fn plant(&self, name: &str, value: &str) {
            self.0.lock().unwrap().insert(name.to_owned(), value.to_owned());
        }
    }

    impl Secrets for Open {
        fn get(&self, name: &str) -> seshat_core_types::Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(name).cloned())
        }
        fn set(&self, name: &str, value: &str) -> seshat_core_types::Result<()> {
            self.plant(name, value);
            Ok(())
        }
        fn delete(&self, name: &str) -> seshat_core_types::Result<bool> {
            Ok(self.0.lock().unwrap().remove(name).is_some())
        }
    }

    #[test]
    fn what_is_kept_cannot_be_read_made_or_moved_by_another() {
        let dir = tempfile::tempdir().unwrap();
        let mut key = Key::of(dir.path()).unwrap();
        key.put_in_place(dir.path()).unwrap();
        let place = Open::default();
        let secrets = Sealed::new(place.clone(), &key).unwrap();
        secrets.set("provider:a", "sk-sécret").unwrap();
        let kept = place.raw("provider:a");
        assert!(kept.starts_with(SEALED) && !kept.contains("sk-"), "{kept}");
        assert_eq!(secrets.get("provider:a").unwrap().as_deref(), Some("sk-sécret"));
        // The same value again is sealed otherwise.
        secrets.set("provider:b", "sk-sécret").unwrap();
        assert_ne!(place.raw("provider:b"), kept);

        // Planted in clear, moved under another name, changed, cut short: ignored.
        let last = if kept.ends_with('0') { '1' } else { '0' };
        for (name, planted) in [
            ("github:account", "theirs".to_owned()),
            ("provider:c", kept.clone()),
            ("provider:a", format!("{}{last}", &kept[..kept.len() - 1])),
            ("provider:a", kept[..kept.len() - 2].to_owned()),
            ("provider:a", format!("{SEALED}zz")),
            ("provider:a", SEALED.to_owned()),
        ] {
            place.plant(name, &planted);
            assert_eq!(secrets.get(name).unwrap(), None, "{name}: {planted}");
        }
        assert!(secrets.delete("provider:c").unwrap());

        // The key of another data folder opens nothing of this one's.
        let other = tempfile::tempdir().unwrap();
        let other = Sealed::new(place.clone(), &Key::of(other.path()).unwrap()).unwrap();
        place.plant("provider:a", &kept);
        other.refuse_old();
        assert_eq!(other.get("provider:a").unwrap(), None);
        assert_eq!(secrets.get("provider:a").unwrap().as_deref(), Some("sk-sécret"));
    }

    #[test]
    fn a_new_key_takes_what_was_kept_before_it_until_it_is_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let place = Open::default();
        place.plant("provider:a", "sk-before");
        let first = Key::of(dir.path()).unwrap();
        assert!(first.is_pending());
        // A start that stopped there finds the same key, and goes on.
        let mut again = Key::of(dir.path()).unwrap();
        assert!(again.is_pending() && again.bytes == first.bytes);
        let secrets = Sealed::new(place.clone(), &again).unwrap();
        assert_eq!(secrets.get("provider:a").unwrap().as_deref(), Some("sk-before"));
        assert!(place.raw("provider:a").starts_with(SEALED));

        again.put_in_place(dir.path()).unwrap();
        secrets.refuse_old();
        let kept = Key::of(dir.path()).unwrap();
        assert!(!kept.is_pending() && kept.bytes == first.bytes);
        assert_eq!(secrets.get("provider:a").unwrap().as_deref(), Some("sk-before"));
        place.plant("provider:a", "theirs");
        assert_eq!(secrets.get("provider:a").unwrap(), None);

        std::fs::write(dir.path().join("secrets.key"), "short").unwrap();
        assert!(Key::of(dir.path()).is_err());
    }
}
