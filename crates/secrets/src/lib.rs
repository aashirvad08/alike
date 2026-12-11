//! Provider credentials (docs/models.md, ADR 0014).
//!
//! A credential lives in the macOS Keychain, as a generic password of this app,
//! and nowhere else: not in a file the app writes, not in a worktree, not in the
//! webview. The webview can store one (it sends the key once, when the user types
//! it) and remove one, and learn whether one exists; it can never read one back.
//! The native side reads a credential only to start an agent session that uses
//! it, and places it only in that agent's environment. [`Cached`] keeps it in the
//! app's memory after the first read, so the user is asked once per app run.
//!
//! [`SecretValue`] holds a credential in memory. It has no `Display`, no
//! `Serialize`, and its `Debug` is redacted, so it cannot end up in a log line, an
//! error message or an IPC response by accident. No Tauri dependency.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

/// Longest credential accepted. Real API keys are far shorter.
pub const MAX_SECRET_BYTES: usize = 4096;

/// A credential. Deliberately hard to leak: see the module documentation.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    /// Checks and wraps a credential the user entered: not empty, not too long,
    /// one line, no control characters. Surrounding whitespace is trimmed (a
    /// pasted key often carries a newline).
    pub fn new(value: &str) -> Result<Self, Error> {
        let value = value.trim();
        if value.is_empty() {
            return Err(Error::Invalid("the key is empty"));
        }
        if value.len() > MAX_SECRET_BYTES {
            return Err(Error::Invalid("the key is too long"));
        }
        if value.chars().any(char::is_control) {
            return Err(Error::Invalid("the key contains control characters"));
        }
        Ok(Self(value.to_owned()))
    }

    /// The credential itself, for the one place that needs it: an agent's
    /// environment.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(<redacted>)")
    }
}

/// Why a secret operation failed. Never contains a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("the Keychain refused: {0}")]
    Keychain(String),
    #[error("there is no secret store on this platform yet")]
    Unsupported,
}

/// Where credentials are kept, by account name (a provider id).
pub trait SecretStore: Send + Sync {
    fn set(&self, account: &str, value: &SecretValue) -> Result<(), Error>;
    /// The credential, or `None` if there is none.
    fn get(&self, account: &str) -> Result<Option<SecretValue>, Error>;
    /// Whether a credential exists, without reading it.
    fn contains(&self, account: &str) -> Result<bool, Error>;
    /// Removes the credential; removing one that does not exist is not an error.
    fn remove(&self, account: &str) -> Result<(), Error>;
    /// The accounts it has credentials for, without reading any.
    fn accounts(&self) -> Result<Vec<String>, Error>;
    /// Which version of the credential the store has, without reading it, or
    /// `None` if it has none. Changes when the credential is replaced; a store
    /// that cannot tell (this default) gives the same answer for every version.
    fn version(&self, account: &str) -> Result<Option<String>, Error> {
        self.contains(account).map(|has| has.then(String::new))
    }
}

/// The login Keychain, one generic password per account, all under `service`.
#[derive(Debug, Clone)]
#[cfg_attr(
    not(target_os = "macos"),
    expect(dead_code, reason = "no secret store on this platform yet")
)]
pub struct Keychain {
    service: String,
    label: String,
}

impl Keychain {
    /// `service` groups the app's items (`com.alike.workspace.providers`); `label`
    /// is what Keychain Access shows for them.
    pub fn new(service: &str, label: &str) -> Self {
        Self {
            service: service.to_owned(),
            label: label.to_owned(),
        }
    }
}

#[cfg(target_os = "macos")]
mod keychain {
    use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
    use security_framework::passwords::{
        PasswordOptions, delete_generic_password, generic_password, set_generic_password_options,
    };

    use super::{Error, Keychain, SecretStore, SecretValue};

    /// `errSecItemNotFound`.
    const NOT_FOUND: i32 = -25300;

    fn keychain_error(error: &security_framework::base::Error) -> Error {
        // The message describes the status code only; it never contains data.
        Error::Keychain(format!(
            "{} ({})",
            error.message().unwrap_or_default(),
            error.code()
        ))
    }

    impl SecretStore for Keychain {
        fn set(&self, account: &str, value: &SecretValue) -> Result<(), Error> {
            let mut options = PasswordOptions::new_generic_password(&self.service, account);
            options.set_label(&format!("{} ({account})", self.label));
            set_generic_password_options(value.expose().as_bytes(), options)
                .map_err(|e| keychain_error(&e))
        }

        fn get(&self, account: &str) -> Result<Option<SecretValue>, Error> {
            match generic_password(PasswordOptions::new_generic_password(
                &self.service,
                account,
            )) {
                Ok(bytes) => {
                    let text = String::from_utf8(bytes)
                        .map_err(|_| Error::Invalid("the stored key is not text"))?;
                    SecretValue::new(&text).map(Some)
                }
                Err(error) if error.code() == NOT_FOUND => Ok(None),
                Err(error) => Err(keychain_error(&error)),
            }
        }

        fn contains(&self, account: &str) -> Result<bool, Error> {
            self.version(account).map(|version| version.is_some())
        }

        /// The item's modification date, read with its other attributes but not
        /// its data, so the user is not asked for their password. To the second:
        /// a key replaced within a second of the last change goes unnoticed.
        fn version(&self, account: &str) -> Result<Option<String>, Error> {
            let found = ItemSearchOptions::new()
                .class(ItemClass::generic_password())
                .service(&self.service)
                .account(account)
                .load_attributes(true)
                .search();
            match found {
                Ok(items) => Ok(items.first().map(|item| {
                    item.simplify_dict()
                        .and_then(|attributes| attributes.get("mdat").cloned())
                        .unwrap_or_default()
                })),
                Err(error) if error.code() == NOT_FOUND => Ok(None),
                Err(error) => Err(keychain_error(&error)),
            }
        }

        fn remove(&self, account: &str) -> Result<(), Error> {
            match delete_generic_password(&self.service, account) {
                Ok(()) => Ok(()),
                Err(error) if error.code() == NOT_FOUND => Ok(()),
                Err(error) => Err(keychain_error(&error)),
            }
        }

        /// Read from the items' attributes, as [`version`](Self::version) is:
        /// the user is not asked for their password.
        fn accounts(&self) -> Result<Vec<String>, Error> {
            let found = ItemSearchOptions::new()
                .class(ItemClass::generic_password())
                .service(&self.service)
                .load_attributes(true)
                .limit(Limit::All)
                .search();
            match found {
                Ok(items) => Ok(items
                    .iter()
                    .filter_map(|item| item.simplify_dict()?.get("acct").cloned())
                    .collect()),
                Err(error) if error.code() == NOT_FOUND => Ok(Vec::new()),
                Err(error) => Err(keychain_error(&error)),
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl SecretStore for Keychain {
    fn set(&self, _: &str, _: &SecretValue) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    fn get(&self, _: &str) -> Result<Option<SecretValue>, Error> {
        Err(Error::Unsupported)
    }
    fn contains(&self, _: &str) -> Result<bool, Error> {
        Ok(false)
    }
    fn remove(&self, _: &str) -> Result<(), Error> {
        Ok(())
    }
    fn accounts(&self) -> Result<Vec<String>, Error> {
        Ok(Vec::new())
    }
}

/// Another store, with each credential kept in memory once it has been read, for
/// as long as this store lives (the app's run). The Keychain is asked once per
/// app run rather than at every launch: each read by an app macOS does not
/// recognize (an unsigned build, rebuilt) asks the user for their password.
/// Saving and removing go through to the store and update what is kept, so a
/// removed or replaced key is never used again, whoever changed it: before a
/// kept one is used, the store is asked (without reading it) which version it
/// has. Only values are kept, never their absence: a key saved elsewhere is
/// still found.
pub struct Cached {
    store: Box<dyn SecretStore>,
    kept: Mutex<HashMap<String, Kept>>,
    /// Held while reading from the store, so reads at the same moment (two
    /// launches, or a view started twice) wait for the first one and share its
    /// answer instead of each asking the user.
    reading: Mutex<()>,
}

#[derive(Clone)]
struct Kept {
    value: SecretValue,
    /// The store's version of it, if the store could say.
    version: Option<String>,
}

impl Cached {
    pub fn new(store: Box<dyn SecretStore>) -> Self {
        Self {
            store,
            kept: Mutex::new(HashMap::new()),
            reading: Mutex::new(()),
        }
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, HashMap<String, Kept>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The value kept, unless the store no longer has it or has another version
    /// (another instance of alike removed or replaced it), which forgets it. A
    /// store that cannot say counts as having the one kept.
    fn still_kept(&self, account: &str) -> Option<SecretValue> {
        let kept = self.kept().get(account).cloned()?;
        let changed = match self.store.version(account) {
            Ok(None) => true,
            Ok(Some(now)) => kept.version.as_ref().is_some_and(|version| *version != now),
            Err(_) => false,
        };
        if changed {
            let mut all = self.kept();
            // Unless it was saved again meanwhile.
            if all.get(account).is_some_and(|k| k.version == kept.version) {
                all.remove(account);
            }
            return None;
        }
        Some(kept.value)
    }

    fn keep(&self, account: &str, value: &SecretValue, version: Option<String>) {
        let kept = Kept {
            value: value.clone(),
            version,
        };
        self.kept().insert(account.to_owned(), kept);
    }
}

impl SecretStore for Cached {
    fn set(&self, account: &str, value: &SecretValue) -> Result<(), Error> {
        let _one_at_a_time = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        self.store.set(account, value)?;
        let version = self.store.version(account).ok().flatten();
        self.keep(account, value, version);
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Option<SecretValue>, Error> {
        if let Some(value) = self.still_kept(account) {
            return Ok(Some(value));
        }
        let _one_at_a_time = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        // Read by whoever held the lock before.
        if let Some(kept) = self.kept().get(account) {
            return Ok(Some(kept.value.clone()));
        }
        // The version before the value: if it changes in between, the next use
        // reads it again rather than keeping an old value as the new version.
        let version = self.store.version(account).ok().flatten();
        let value = self.store.get(account)?;
        if let Some(value) = &value {
            self.keep(account, value, version);
        }
        Ok(value)
    }
    fn contains(&self, account: &str) -> Result<bool, Error> {
        if self.still_kept(account).is_some() {
            return Ok(true);
        }
        self.store.contains(account)
    }
    fn remove(&self, account: &str) -> Result<(), Error> {
        // After a read that is under way, which would keep it again.
        let _one_at_a_time = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        self.kept().remove(account);
        self.store.remove(account)
    }
    fn accounts(&self) -> Result<Vec<String>, Error> {
        self.store.accounts()
    }
}

/// Credentials in memory only, for tests and for a machine without a store.
#[derive(Debug, Default)]
pub struct MemoryStore {
    values: Mutex<Memory>,
}

/// Each value with the number of the save that stored it, and how many saves
/// there have been.
type Memory = (HashMap<String, (SecretValue, u64)>, u64);

impl SecretStore for MemoryStore {
    fn set(&self, account: &str, value: &SecretValue) -> Result<(), Error> {
        let mut guard = self.lock();
        let (values, saves) = &mut *guard;
        *saves += 1;
        values.insert(account.to_owned(), (value.clone(), *saves));
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Option<SecretValue>, Error> {
        Ok(self.lock().0.get(account).map(|(value, _)| value.clone()))
    }
    fn contains(&self, account: &str) -> Result<bool, Error> {
        Ok(self.lock().0.contains_key(account))
    }
    fn remove(&self, account: &str) -> Result<(), Error> {
        self.lock().0.remove(account);
        Ok(())
    }
    fn accounts(&self) -> Result<Vec<String>, Error> {
        let mut accounts: Vec<String> = self.lock().0.keys().cloned().collect();
        accounts.sort();
        Ok(accounts)
    }
    fn version(&self, account: &str) -> Result<Option<String>, Error> {
        Ok(self.lock().0.get(account).map(|(_, save)| save.to_string()))
    }
}

impl MemoryStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.values.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_never_printed() {
        let secret = SecretValue::new("sk-test-not-a-real-key").unwrap();
        assert_eq!(format!("{secret:?}"), "SecretValue(<redacted>)");
        assert!(!format!("{:?}", Some(secret.clone())).contains("sk-test"));
        assert_eq!(secret.expose(), "sk-test-not-a-real-key");
    }

    /// Counts reads of the values, as the Keychain would prompt for them.
    #[derive(Default)]
    struct Counting {
        store: MemoryStore,
        reads: std::sync::atomic::AtomicUsize,
    }

    impl SecretStore for std::sync::Arc<Counting> {
        fn set(&self, account: &str, value: &SecretValue) -> Result<(), Error> {
            self.store.set(account, value)
        }
        fn get(&self, account: &str) -> Result<Option<SecretValue>, Error> {
            self.reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.store.get(account)
        }
        fn contains(&self, account: &str) -> Result<bool, Error> {
            self.store.contains(account)
        }
        fn remove(&self, account: &str) -> Result<(), Error> {
            self.store.remove(account)
        }
        fn accounts(&self) -> Result<Vec<String>, Error> {
            self.store.accounts()
        }
        fn version(&self, account: &str) -> Result<Option<String>, Error> {
            self.store.version(account)
        }
    }

    #[test]
    fn a_kept_key_is_read_from_the_store_once_and_never_after_it_is_removed() {
        let inner = std::sync::Arc::new(Counting::default());
        let key = SecretValue::new("sk-test-not-a-real-key").unwrap();
        inner.store.set("openai", &key).unwrap();
        let cached = Cached::new(Box::new(inner.clone()));
        let reads = || inner.reads.load(std::sync::atomic::Ordering::Relaxed);

        assert!(cached.contains("openai").unwrap());
        assert_eq!(reads(), 0, "knowing it is there reads nothing");
        for _ in 0..3 {
            assert_eq!(cached.get("openai").unwrap(), Some(key.clone()));
        }
        assert_eq!(reads(), 1);

        // Replaced: the new key, still without a read.
        let other = SecretValue::new("sk-test-another-key").unwrap();
        cached.set("openai", &other).unwrap();
        assert_eq!(cached.get("openai").unwrap(), Some(other));
        assert_eq!(reads(), 1);

        // Removed: gone from the store and from memory.
        cached.remove("openai").unwrap();
        assert_eq!(cached.get("openai").unwrap(), None);
        assert!(!cached.contains("openai").unwrap());
        assert!(inner.store.get("openai").unwrap().is_none());

        // Absence is not kept: a key saved elsewhere is found.
        inner.store.set("openai", &key).unwrap();
        assert_eq!(cached.get("openai").unwrap(), Some(key));
    }

    #[test]
    fn a_kept_key_removed_by_another_process_is_not_used() {
        let inner = std::sync::Arc::new(Counting::default());
        let key = SecretValue::new("sk-test-not-a-real-key").unwrap();
        inner.store.set("openai", &key).unwrap();
        let cached = Cached::new(Box::new(inner.clone()));
        assert_eq!(cached.get("openai").unwrap(), Some(key));
        // Not through this cache.
        inner.store.remove("openai").unwrap();
        assert!(!cached.contains("openai").unwrap());
        assert_eq!(cached.get("openai").unwrap(), None);
        let other = SecretValue::new("sk-test-another-key").unwrap();
        inner.store.set("openai", &other).unwrap();
        assert_eq!(cached.get("openai").unwrap(), Some(other));
    }

    #[test]
    fn a_kept_key_replaced_by_another_process_is_read_again() {
        let inner = std::sync::Arc::new(Counting::default());
        let key = SecretValue::new("sk-test-not-a-real-key").unwrap();
        inner.store.set("openai", &key).unwrap();
        let cached = Cached::new(Box::new(inner.clone()));
        let reads = || inner.reads.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(cached.get("openai").unwrap(), Some(key.clone()));
        assert_eq!(cached.get("openai").unwrap(), Some(key));
        assert_eq!(reads(), 1);

        // Not through this cache.
        let other = SecretValue::new("sk-test-another-key").unwrap();
        inner.store.set("openai", &other).unwrap();
        assert_eq!(cached.get("openai").unwrap(), Some(other.clone()));
        assert_eq!(cached.get("openai").unwrap(), Some(other));
        assert_eq!(reads(), 2);

        // Its own saves are known without a read.
        let third = SecretValue::new("sk-test-third-key").unwrap();
        cached.set("openai", &third).unwrap();
        assert_eq!(cached.get("openai").unwrap(), Some(third));
        assert_eq!(reads(), 2);
    }

    #[test]
    fn reads_at_the_same_moment_ask_the_store_once() {
        /// Slow, as a Keychain prompt waiting for the user is.
        struct Slow(std::sync::Arc<Counting>);
        impl SecretStore for Slow {
            fn set(&self, account: &str, value: &SecretValue) -> Result<(), Error> {
                self.0.store.set(account, value)
            }
            fn get(&self, account: &str) -> Result<Option<SecretValue>, Error> {
                std::thread::sleep(std::time::Duration::from_millis(200));
                self.0.get(account)
            }
            fn contains(&self, account: &str) -> Result<bool, Error> {
                self.0.store.contains(account)
            }
            fn remove(&self, account: &str) -> Result<(), Error> {
                self.0.store.remove(account)
            }
            fn accounts(&self) -> Result<Vec<String>, Error> {
                self.0.store.accounts()
            }
        }
        let inner = std::sync::Arc::new(Counting::default());
        inner
            .store
            .set(
                "openai",
                &SecretValue::new("sk-test-not-a-real-key").unwrap(),
            )
            .unwrap();
        let cached = std::sync::Arc::new(Cached::new(Box::new(Slow(inner.clone()))));
        let readers: Vec<_> = (0..4)
            .map(|_| {
                let cached = cached.clone();
                std::thread::spawn(move || cached.get("openai").unwrap().is_some())
            })
            .collect();
        assert!(readers.into_iter().all(|r| r.join().unwrap()));
        assert_eq!(inner.reads.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn keys_are_checked_and_trimmed() {
        assert_eq!(
            SecretValue::new("  key-with-newline\n").unwrap().expose(),
            "key-with-newline"
        );
        assert!(SecretValue::new("   ").is_err());
        assert!(SecretValue::new("two\nlines").is_err());
        assert!(SecretValue::new(&"x".repeat(MAX_SECRET_BYTES + 1)).is_err());
        // Errors say what is wrong, never what was entered.
        let error = SecretValue::new("bad\u{7}key").unwrap_err();
        assert!(!error.to_string().contains("bad"));
    }

    #[test]
    fn the_memory_store_stores_checks_and_forgets() {
        let store = MemoryStore::default();
        let key = SecretValue::new("sk-test-1").unwrap();
        assert!(!store.contains("anthropic").unwrap());
        store.set("anthropic", &key).unwrap();
        store.set("openai", &key).unwrap();
        assert!(store.contains("anthropic").unwrap());
        assert_eq!(store.get("anthropic").unwrap(), Some(key));
        assert_eq!(store.accounts().unwrap(), ["anthropic", "openai"]);
        store.remove("anthropic").unwrap();
        store.remove("anthropic").unwrap();
        assert_eq!(store.get("anthropic").unwrap(), None);
        assert_eq!(store.accounts().unwrap(), ["openai"]);
    }
}
