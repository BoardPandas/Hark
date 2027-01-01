//! Hark BYOK key resolution and storage: role env override (`HARK_STT_KEY` /
//! `HARK_CLEANUP_KEY`) first, then the OS keychain via `keyring`. No type in
//! this crate carries key material, so nothing here can Debug/Display a key.
//!
//! The env override is the dev/CI path (keys injected at run time, e.g. by
//! Doppler); the keychain is the end-user path (the settings UI paste field
//! writes the same slots via [`store_key`]). Keys never live in TOML. The
//! account is the provider label, shared between the STT and cleanup roles
//! by design (one key per provider); `voice.provider.key_account` covers the
//! two-distinct-openai-compatible-endpoints edge.
//!
//! No test in this crate may touch the real OS keyring (Phase 3 lesson):
//! backend interactions stay behind pure, separately-tested mapping
//! functions, and the empty-key guard returns before any backend call.

use thiserror::Error;

/// Environment variable that overrides the OS keychain for the STT role.
pub const ENV_OVERRIDE: &str = "HARK_STT_KEY";

/// Environment variable that overrides the OS keychain for the cleanup role.
pub const CLEANUP_ENV_OVERRIDE: &str = "HARK_CLEANUP_KEY";

/// Environment variable that overrides the OS keychain for the 256-bit local
/// storage encryption master key (standard base64, 32 raw bytes).
pub const STORAGE_KEY_ENV_OVERRIDE: &str = "HARK_STORAGE_KEY";

/// Optional comma-separated base64 older 256-bit master keys for dual-read
/// key rotation of local encrypted storage.
pub const STORAGE_LEGACY_KEYS_ENV: &str = "HARK_STORAGE_LEGACY_KEYS";

/// OS keychain account holding Hark's 256-bit local storage encryption key.
pub const STORAGE_KEY_ACCOUNT: &str = "storage-master-key";

/// Windows account matching is case-insensitive. Keep this slot reserved
/// on every platform so a settings file can safely move between systems.
pub fn is_storage_account(account: &str) -> bool {
    account.trim().eq_ignore_ascii_case(STORAGE_KEY_ACCOUNT)
}

fn check_provider_account(account: &str) -> Result<(), KeyError> {
    if is_storage_account(account) {
        return Err(KeyError::Backend {
            account: STORAGE_KEY_ACCOUNT.into(),
            detail: "this account is reserved for encrypted storage".into(),
        });
    }
    Ok(())
}

/// Keychain service name; the account is the provider label ("deepgram").
const KEYRING_SERVICE: &str = "hark";

// Schema 7 left the old Groq key in place (cleanup can still use it). An
// explicit Remove must survive restarts, even without a settings Save. Keep
// this non-secret marker outside the service selectable by provider accounts.
fn groq_removal_marker() -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("hark-migrations", "groq-to-openai-compatible-removed")
}

fn groq_destination(account: &str) -> bool {
    const DESTINATION: &str = "openai-compatible";
    account == DESTINATION || (cfg!(windows) && account.eq_ignore_ascii_case(DESTINATION))
}

/// Key-resolution failures. Variants carry account labels and backend
/// diagnostics only (never key material), so every variant is safe to log.
#[derive(Debug, Error)]
pub enum KeyError {
    #[error(
        "no API key for \"{account}\": set the {env_var} environment variable \
         or store a key in the OS keychain (service \"hark\", account \"{account}\")"
    )]
    Missing { account: String, env_var: String },

    #[error("OS keychain error for \"{account}\": {detail}")]
    Backend { account: String, detail: String },

    #[error("refusing to store an empty API key for \"{account}\"")]
    EmptyKey { account: String },

    #[error("the key for Hark's encrypted storage is missing from the OS keychain")]
    StorageKeyMissing,

    #[error(
        "{STORAGE_KEY_ENV_OVERRIDE} is set and overrides the stored key. Remove it, \
         then restore the recovery key"
    )]
    StorageKeyOverridden,
}

/// Non-destructive presence check result for a stored key. Carries backend
/// diagnostics only, never key material, so it is safe to log or display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyStatus {
    Stored,
    Missing,
    /// The backend failed; the UI shows the detail instead of guessing.
    Backend(String),
}

/// Store `key` (trimmed) in the OS keychain under `account`. Empty or
/// whitespace-only keys are rejected before the backend is touched, so a
/// stray paste can never blank out a working slot.
pub fn store_key(account: &str, key: &str) -> Result<(), KeyError> {
    check_provider_account(account)?;
    store_secret(account, key)
}

fn store_secret(account: &str, key: &str) -> Result<(), KeyError> {
    let key = key.trim();
    if key.is_empty() {
        return Err(KeyError::EmptyKey {
            account: account.to_string(),
        });
    }
    let entry = open_entry(account)?;
    entry.set_password(key).map_err(|e| KeyError::Backend {
        account: account.to_string(),
        detail: e.to_string(),
    })
}

/// Remove the stored key for `account`. Deleting a key that is not there is
/// success (the desired state holds), so the UI Remove button is idempotent.
pub fn delete_key(account: &str) -> Result<(), KeyError> {
    check_provider_account(account)?;
    let entry = open_entry(account)?;
    delete_with(
        account,
        || groq_removal_marker()?.set_password("removed"),
        || entry.delete_credential(),
    )
}

fn delete_with(
    account: &str,
    mark_removed: impl FnOnce() -> keyring::Result<()>,
    delete: impl FnOnce() -> keyring::Result<()>,
) -> Result<(), KeyError> {
    if groq_destination(account) {
        // Record intent first. A failed marker write must not leave an
        // empty slot that the next launch will silently refill.
        mark_removed().map_err(|e| KeyError::Backend {
            account: account.to_string(),
            detail: format!("could not record key removal ({e})"),
        })?;
    }
    map_delete_outcome(delete(), account)
}

/// Whether a key is stored for `account`. The stored value is read and
/// immediately dropped; it never crosses this function's boundary.
pub fn key_status(account: &str) -> KeyStatus {
    if let Err(e) = check_provider_account(account) {
        return KeyStatus::Backend(e.to_string());
    }
    match keyring::Entry::new(KEYRING_SERVICE, account) {
        Ok(entry) => status_from_read(entry.get_password().map(drop)),
        Err(e) => KeyStatus::Backend(e.to_string()),
    }
}

fn open_entry(account: &str) -> Result<keyring::Entry, KeyError> {
    keyring::Entry::new(KEYRING_SERVICE, account).map_err(|e| KeyError::Backend {
        account: account.to_string(),
        detail: e.to_string(),
    })
}

/// Pure delete-outcome mapping: `NoEntry` is success, everything else is a
/// backend error. Unit-testable without a real keyring.
fn map_delete_outcome(outcome: Result<(), keyring::Error>, account: &str) -> Result<(), KeyError> {
    match outcome {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(KeyError::Backend {
            account: account.to_string(),
            detail: e.to_string(),
        }),
    }
}

/// Pure status mapping over an already-value-stripped read result.
/// Unit-testable without a real keyring.
fn status_from_read(read: Result<(), keyring::Error>) -> KeyStatus {
    match read {
        Ok(()) => KeyStatus::Stored,
        Err(keyring::Error::NoEntry) => KeyStatus::Missing,
        Err(e) => KeyStatus::Backend(e.to_string()),
    }
}

/// What [`copy_key_if_empty`] did. Labels only, never key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyOutcome {
    Copied,
    /// The destination already holds a key, and a stored key is never
    /// overwritten: it may belong to a different endpoint.
    DestinationOccupied,
    /// No eligible source key: absent, blank, or explicitly removed from
    /// the migrated account.
    SourceMissing,
}

/// Copy the OS keychain secret under `from` into `to`, only when `to` is
/// empty. Keychain to keychain: the env overrides play no part, since they
/// are not stored anywhere to copy. The source entry is left in place.
///
/// For a config migration that moved a provider to a new account name. The
/// caller decides when that happened. A Groq key the user removed from its
/// new slot is no longer eligible, even if the old slot is still populated.
pub fn copy_key_if_empty(from: &str, to: &str) -> Result<CopyOutcome, KeyError> {
    check_provider_account(from)?;
    check_provider_account(to)?;
    copy_with(from, to, read_keyring, store_key, || {
        groq_removal_marker()?.get_password().map(drop)
    })
}

/// Pure copy decision over an injected store, unit-testable without a real
/// keyring. The destination is checked first, so an occupied slot never even
/// reads the source.
fn copy_with(
    from: &str,
    to: &str,
    mut read: impl FnMut(&str) -> Result<Option<String>, String>,
    write: impl FnOnce(&str, &str) -> Result<(), KeyError>,
    removal_marker: impl FnOnce() -> keyring::Result<()>,
) -> Result<CopyOutcome, KeyError> {
    let backend = |account: &str, detail: String| KeyError::Backend {
        account: account.to_string(),
        detail,
    };
    match read(to) {
        Ok(Some(existing)) if !existing.trim().is_empty() => {
            return Ok(CopyOutcome::DestinationOccupied)
        }
        Ok(_) => {}
        Err(detail) => return Err(backend(to, detail)),
    }
    if from == "groq" && groq_destination(to) {
        match removal_marker() {
            Ok(()) => return Ok(CopyOutcome::SourceMissing),
            Err(keyring::Error::NoEntry) => {}
            Err(e) => return Err(backend(to, format!("could not check key removal ({e})"))),
        }
    }
    let key = match read(from) {
        Ok(Some(key)) if !key.trim().is_empty() => key,
        Ok(_) => return Ok(CopyOutcome::SourceMissing),
        Err(detail) => return Err(backend(from, detail)),
    };
    write(to, &key)?;
    Ok(CopyOutcome::Copied)
}

/// Resolve the STT API key for a provider label.
pub fn resolve_key(provider: &str) -> Result<String, KeyError> {
    resolve_key_for(ENV_OVERRIDE, provider)
}

/// Resolve a key for any role: `env_var` (if set and non-empty) beats the OS
/// keychain entry under `account`. The keychain is not touched at all when
/// the env override is present.
pub fn resolve_key_for(env_var: &str, account: &str) -> Result<String, KeyError> {
    check_provider_account(account)?;
    let env = std::env::var(env_var).ok();
    pick(env, || read_keyring(account), env_var, account)
}

/// Pure precedence logic, unit-testable without process env or a real
/// keychain. `stored` is lazy so the env path never touches the backend.
fn pick(
    env: Option<String>,
    stored: impl FnOnce() -> Result<Option<String>, String>,
    env_var: &str,
    account: &str,
) -> Result<String, KeyError> {
    // An empty env var is treated as unset: `HARK_STT_KEY= hark-cli` must not
    // silently authenticate with an empty key.
    if let Some(key) = env.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        return Ok(key.to_owned());
    }
    match stored() {
        Ok(Some(key)) => Ok(key),
        Ok(None) => Err(KeyError::Missing {
            account: account.to_string(),
            env_var: env_var.to_string(),
        }),
        Err(detail) => Err(KeyError::Backend {
            account: account.to_string(),
            detail,
        }),
    }
}

/// Read the stored key. `Ok(None)` means "no entry" (a normal state);
/// `Err` is a real backend failure. Error strings from `keyring` describe
/// the backend condition and never echo stored secrets.
fn read_keyring(account: &str) -> Result<Option<String>, String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, account).map_err(|e| e.to_string())?;
    match entry.get_password() {
        Ok(key) => Ok(Some(key)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Resolve (or on first encrypted run, generate and store) Hark's 256-bit
/// local storage key bundle (`hark.db` + meeting audio).
///
/// Precedence: `HARK_STORAGE_KEY` env override beats the OS keychain (without
/// touching the keychain). Optional `HARK_STORAGE_LEGACY_KEYS` provides
/// comma-separated older base64 master keys for dual-read key rotation.
/// Fails closed on any keychain backend or decoding error — never falls back
/// to plaintext and never overwrites a corrupt stored key.
pub fn resolve_or_create_storage_keys() -> Result<hark_crypto::StorageKeys, KeyError> {
    bundle(resolve_storage_master_with(
        std::env::var(STORAGE_KEY_ENV_OVERRIDE).ok(),
        || read_keyring(STORAGE_KEY_ACCOUNT),
        |encoded| store_secret(STORAGE_KEY_ACCOUNT, encoded),
        || hark_crypto::MasterKey::generate().map_err(storage_backend),
    )?)
}

/// Resolve the storage keys for data that is already encrypted. A new key
/// could never open it, so a missing one is [`KeyError::StorageKeyMissing`]
/// and nothing is written to the keychain.
pub fn resolve_existing_storage_keys() -> Result<hark_crypto::StorageKeys, KeyError> {
    bundle(storage_master_key()?)
}

/// The key that protects local storage, for the recovery key the user saves.
/// Never creates one.
pub fn storage_master_key() -> Result<hark_crypto::MasterKey, KeyError> {
    resolve_storage_master_with(
        std::env::var(STORAGE_KEY_ENV_OVERRIDE).ok(),
        || read_keyring(STORAGE_KEY_ACCOUNT),
        |_| Err(KeyError::StorageKeyMissing),
        || Err(KeyError::StorageKeyMissing),
    )
}

/// Replace the stored storage key with one the user restored. The caller has
/// already proven that `key` opens the database; the key it replaces cannot.
pub fn restore_storage_master_key(key: &hark_crypto::MasterKey) -> Result<(), KeyError> {
    restore_with(
        std::env::var(STORAGE_KEY_ENV_OVERRIDE).ok(),
        key,
        |encoded| store_secret(STORAGE_KEY_ACCOUNT, encoded),
    )
}

fn restore_with(
    env: Option<String>,
    key: &hark_crypto::MasterKey,
    write: impl FnOnce(&str) -> Result<(), KeyError>,
) -> Result<(), KeyError> {
    // The override would still win at the next launch, so the restore would
    // look done and the history would stay locked.
    if env.is_some_and(|v| !v.trim().is_empty()) {
        return Err(KeyError::StorageKeyOverridden);
    }
    write(&key.to_base64())
}

fn storage_backend(e: hark_crypto::CryptoError) -> KeyError {
    KeyError::Backend {
        account: STORAGE_KEY_ACCOUNT.to_string(),
        detail: e.to_string(),
    }
}

fn bundle(primary: hark_crypto::MasterKey) -> Result<hark_crypto::StorageKeys, KeyError> {
    let legacy_env = std::env::var(STORAGE_LEGACY_KEYS_ENV).ok();
    let legacy = parse_legacy_master_keys(legacy_env.as_deref())?;
    hark_crypto::StorageKeys::from_master(&primary, &legacy).map_err(storage_backend)
}

/// Pure storage-key resolution logic, unit-testable without process env or a
/// real OS keyring.
fn resolve_storage_master_with(
    env: Option<String>,
    read: impl FnOnce() -> Result<Option<String>, String>,
    write: impl FnOnce(&str) -> Result<(), KeyError>,
    generate: impl FnOnce() -> Result<hark_crypto::MasterKey, KeyError>,
) -> Result<hark_crypto::MasterKey, KeyError> {
    let backend = |detail: String| KeyError::Backend {
        account: STORAGE_KEY_ACCOUNT.to_string(),
        detail,
    };
    if let Some(raw) = env.filter(|v| !v.trim().is_empty()) {
        return hark_crypto::MasterKey::from_base64(&raw).map_err(|e| {
            backend(format!(
                "{STORAGE_KEY_ENV_OVERRIDE} is not a valid 256-bit base64 key ({e})"
            ))
        });
    }
    match read() {
        Ok(Some(stored)) if !stored.trim().is_empty() => {
            hark_crypto::MasterKey::from_base64(&stored).map_err(|e| {
                backend(format!(
                    "stored encryption key is malformed and will not be overwritten ({e})"
                ))
            })
        }
        Ok(_) => {
            let fresh = generate()?;
            let encoded = fresh.to_base64();
            write(&encoded)?;
            Ok(fresh)
        }
        Err(detail) => Err(backend(detail)),
    }
}

fn parse_legacy_master_keys(raw: Option<&str>) -> Result<Vec<hark_crypto::MasterKey>, KeyError> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let mut keys = Vec::new();
    for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let key = hark_crypto::MasterKey::from_base64(part).map_err(|e| KeyError::Backend {
            account: STORAGE_KEY_ACCOUNT.to_string(),
            detail: format!("{STORAGE_LEGACY_KEYS_ENV} contains an invalid key ({e})"),
        })?;
        keys.push(key);
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENTINEL: &str = "sk-SENTINEL-NEVER-IN-LOGS";

    #[test]
    fn provider_accounts_cannot_select_the_storage_secret() {
        for name in [
            STORAGE_KEY_ACCOUNT,
            " STORAGE-MASTER-KEY ",
            "Storage-Master-Key",
        ] {
            assert!(check_provider_account(name).is_err());
        }
        assert!(check_provider_account("my-cleanup-provider").is_ok());
    }

    #[test]
    fn env_beats_keyring() {
        let got = pick(
            Some(SENTINEL.to_string()),
            || panic!("keychain must not be touched when the env override is set"),
            ENV_OVERRIDE,
            "deepgram",
        )
        .expect("env key resolves");
        assert_eq!(got, SENTINEL);
    }

    #[test]
    fn env_keys_ignore_surrounding_whitespace_without_reading_the_keychain() {
        for role in [ENV_OVERRIDE, CLEANUP_ENV_OVERRIDE] {
            let key = pick(
                Some(format!(" \t{SENTINEL}\r\n")),
                || panic!("unexpected keychain read"),
                role,
                "test",
            )
            .unwrap();
            assert_eq!(key, SENTINEL);
        }
    }

    #[test]
    fn keyring_used_when_env_absent() {
        let got = pick(
            None,
            || Ok(Some("from-keyring".to_string())),
            ENV_OVERRIDE,
            "deepgram",
        )
        .expect("stored key resolves");
        assert_eq!(got, "from-keyring");
    }

    #[test]
    fn empty_env_var_falls_through_to_keyring() {
        let got = pick(
            Some("   ".to_string()),
            || Ok(Some("from-keyring".to_string())),
            ENV_OVERRIDE,
            "deepgram",
        )
        .expect("blank env override is ignored");
        assert_eq!(got, "from-keyring");
    }

    #[test]
    fn a_missing_key_error_names_the_env_var_and_the_account() {
        // Each role must point at its own variable, and the account is
        // whatever the caller passed (`voice.provider.key_account`), not a
        // hard-coded provider label.
        for (role_var, named_var, account) in [
            (ENV_OVERRIDE, "HARK_STT_KEY", "deepgram"),
            (CLEANUP_ENV_OVERRIDE, "HARK_CLEANUP_KEY", "openai"),
            (CLEANUP_ENV_OVERRIDE, "HARK_CLEANUP_KEY", "my-alt-endpoint"),
        ] {
            let err = pick(None, || Ok(None), role_var, account).expect_err("must be Missing");
            assert!(matches!(err, KeyError::Missing { .. }));
            let msg = err.to_string();
            assert!(msg.contains(named_var), "names the variable to set: {msg}");
            assert!(msg.contains(account), "names the account: {msg}");
        }
    }

    #[test]
    fn backend_failure_surfaces_detail() {
        let err = pick(
            None,
            || Err("credential store locked".to_string()),
            ENV_OVERRIDE,
            "openai",
        )
        .expect_err("must be Backend");
        assert!(matches!(err, KeyError::Backend { .. }));
        assert!(err.to_string().contains("credential store locked"));
    }

    #[test]
    fn empty_and_whitespace_keys_are_rejected_before_the_backend() {
        // These calls return before Entry::new, so this test never touches
        // the real OS keyring even though it goes through the public API.
        for bad in ["", "   ", "\t\n"] {
            let err = store_key("deepgram", bad).expect_err("must reject");
            assert!(matches!(err, KeyError::EmptyKey { .. }));
            let msg = err.to_string();
            assert!(msg.contains("deepgram"), "error names the account: {msg}");
        }
    }

    #[test]
    fn delete_treats_no_entry_as_success() {
        assert!(map_delete_outcome(Ok(()), "deepgram").is_ok());
        assert!(
            map_delete_outcome(Err(keyring::Error::NoEntry), "deepgram").is_ok(),
            "removing an absent key is the desired state, not an error"
        );
    }

    #[test]
    fn delete_backend_failure_surfaces_detail() {
        let err = map_delete_outcome(
            Err(keyring::Error::PlatformFailure(Box::new(
                std::io::Error::other("credential store locked"),
            ))),
            "openai",
        )
        .expect_err("must be Backend");
        assert!(matches!(err, KeyError::Backend { .. }));
        assert!(err.to_string().contains("credential store locked"));
        assert!(err.to_string().contains("openai"));
    }

    // --- copy_key_if_empty, over a fake store ---

    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    struct FakeStore {
        keys: RefCell<HashMap<String, String>>,
        reads: RefCell<Vec<String>>,
        removed: Cell<bool>,
    }

    impl FakeStore {
        fn with(entries: &[(&str, &str)]) -> Self {
            FakeStore {
                keys: RefCell::new(
                    entries
                        .iter()
                        .map(|(a, k)| (a.to_string(), k.to_string()))
                        .collect(),
                ),
                reads: RefCell::new(Vec::new()),
                removed: Cell::new(false),
            }
        }

        fn copy(&self, from: &str, to: &str) -> Result<CopyOutcome, KeyError> {
            copy_with(
                from,
                to,
                |account| {
                    self.reads.borrow_mut().push(account.to_string());
                    Ok(self.keys.borrow().get(account).cloned())
                },
                |account, key| {
                    self.keys
                        .borrow_mut()
                        .insert(account.to_string(), key.to_string());
                    Ok(())
                },
                || {
                    self.removed
                        .get()
                        .then_some(())
                        .ok_or(keyring::Error::NoEntry)
                },
            )
        }

        fn remove(&self, account: &str) {
            delete_with(
                account,
                || {
                    self.removed.set(true);
                    Ok(())
                },
                || {
                    self.keys.borrow_mut().remove(account);
                    Ok(())
                },
            )
            .unwrap();
        }

        fn get(&self, account: &str) -> Option<String> {
            self.keys.borrow().get(account).cloned()
        }
    }

    #[test]
    fn an_explicit_removal_prevents_reimport_without_deleting_the_cleanup_key() {
        let store = FakeStore::with(&[("groq", SENTINEL), ("deepgram", "other")]);
        let to = "openai-compatible";
        store.remove("deepgram");
        assert_eq!(store.copy("groq", to).unwrap(), CopyOutcome::Copied);
        store.remove(to);
        store.reads.borrow_mut().clear();
        assert_eq!(store.copy("groq", to).unwrap(), CopyOutcome::SourceMissing);
        assert_eq!(*store.reads.borrow(), [to]);
        assert_eq!(store.get(to), None);
        assert_eq!(store.get("groq").as_deref(), Some(SENTINEL));
    }

    #[test]
    fn marker_errors_block_removal_or_reimport_but_allow_a_later_retry() {
        let to = "openai-compatible";
        let locked = || Err(keyring::Error::NoDefaultStore);
        assert!(delete_with(to, locked, || panic!("unrecorded removal")).is_err());
        let store = FakeStore::with(&[("groq", SENTINEL)]);
        assert!(copy_with(
            "groq",
            to,
            |account| Ok(store.get(account)),
            |_, _| panic!("uncertain removal status"),
            locked,
        )
        .is_err());
        // A failed first copy is different from an explicit removal.
        assert!(copy_with(
            "groq",
            to,
            |account| Ok(store.get(account)),
            |account, _| Err(KeyError::Backend {
                account: account.to_string(),
                detail: "locked".into(),
            }),
            || Err(keyring::Error::NoEntry),
        )
        .is_err());
        assert_eq!(store.copy("groq", to).unwrap(), CopyOutcome::Copied);
    }

    #[test]
    fn an_empty_destination_receives_the_source_key() {
        let store = FakeStore::with(&[("old", SENTINEL)]);
        assert_eq!(store.copy("old", "new").unwrap(), CopyOutcome::Copied);
        assert_eq!(store.get("new").as_deref(), Some(SENTINEL));
        assert_eq!(
            store.get("old").as_deref(),
            Some(SENTINEL),
            "a copy, not a move"
        );
    }

    #[test]
    fn an_occupied_destination_is_never_overwritten_or_even_compared() {
        let store = FakeStore::with(&[("old", SENTINEL), ("new", "someone-elses-key")]);
        assert_eq!(
            store.copy("old", "new").unwrap(),
            CopyOutcome::DestinationOccupied
        );
        assert_eq!(store.get("new").as_deref(), Some("someone-elses-key"));
        assert_eq!(
            *store.reads.borrow(),
            vec!["new".to_string()],
            "the source is not read once the destination is known to be taken"
        );
    }

    #[test]
    fn a_missing_or_blank_source_copies_nothing() {
        let empty = FakeStore::with(&[]);
        assert_eq!(
            empty.copy("old", "new").unwrap(),
            CopyOutcome::SourceMissing
        );
        assert_eq!(empty.get("new"), None);

        let blank = FakeStore::with(&[("old", "  ")]);
        assert_eq!(
            blank.copy("old", "new").unwrap(),
            CopyOutcome::SourceMissing
        );
        assert_eq!(blank.get("new"), None);
    }

    #[test]
    fn a_blank_destination_counts_as_empty() {
        let store = FakeStore::with(&[("old", SENTINEL), ("new", "")]);
        assert_eq!(store.copy("old", "new").unwrap(), CopyOutcome::Copied);
        assert_eq!(store.get("new").as_deref(), Some(SENTINEL));
    }

    #[test]
    fn copy_backend_failures_name_the_account_and_never_the_key() {
        let err = copy_with(
            "old",
            "new",
            |account| {
                if account == "new" {
                    Ok(None)
                } else {
                    Err("store locked".to_string())
                }
            },
            |_, _| panic!("nothing may be written after a failed read"),
            || panic!("not a Groq migration"),
        )
        .unwrap_err();
        let text = format!("{err} {err:?}");
        assert!(
            text.contains("old") && text.contains("store locked"),
            "{text}"
        );

        let write_failure = copy_with(
            "old",
            "new",
            |account| Ok((account == "old").then(|| SENTINEL.to_string())),
            |account, _| {
                Err(KeyError::Backend {
                    account: account.to_string(),
                    detail: "write refused".to_string(),
                })
            },
            || panic!("not a Groq migration"),
        )
        .unwrap_err();
        let text = format!("{write_failure} {write_failure:?}");
        assert!(!text.contains(SENTINEL), "an error leaked the key: {text}");
    }

    #[test]
    fn key_status_maps_all_three_shapes() {
        assert_eq!(status_from_read(Ok(())), KeyStatus::Stored);
        assert_eq!(
            status_from_read(Err(keyring::Error::NoEntry)),
            KeyStatus::Missing
        );
        match status_from_read(Err(keyring::Error::PlatformFailure(Box::new(
            std::io::Error::other("store unavailable"),
        )))) {
            KeyStatus::Backend(detail) => assert!(detail.contains("store unavailable")),
            other => panic!("expected Backend, got {other:?}"),
        }
    }

    #[test]
    fn storage_master_key_env_override_beats_keychain_and_never_writes() {
        let generated = hark_crypto::MasterKey::generate().unwrap();
        let b64 = generated.to_base64().to_string();
        let resolved = resolve_storage_master_with(
            Some(b64),
            || panic!("keychain read must not run when env is set"),
            |_| panic!("keychain write must not run when env is set"),
            || panic!("keygen must not run when env is set"),
        )
        .unwrap();
        assert_eq!(
            *resolved.derive_subkey(b"s", b"i").unwrap(),
            *generated.derive_subkey(b"s", b"i").unwrap()
        );
    }

    #[test]
    fn storage_master_key_generates_and_persists_only_when_absent() {
        let mut stored = None::<String>;
        let key = resolve_storage_master_with(
            None,
            || Ok(None),
            |encoded| {
                stored = Some(encoded.to_string());
                Ok(())
            },
            || hark_crypto::MasterKey::generate().map_err(storage_backend),
        )
        .unwrap();
        let persisted = stored.expect("fresh key must be stored");
        let reloaded = resolve_storage_master_with(
            None,
            || Ok(Some(persisted.clone())),
            |_| panic!("existing key must not be overwritten"),
            || panic!("existing key must not regenerate"),
        )
        .unwrap();
        assert_eq!(
            *key.derive_subkey(b"s", b"i").unwrap(),
            *reloaded.derive_subkey(b"s", b"i").unwrap()
        );
    }

    #[test]
    fn a_missing_key_for_encrypted_data_is_reported_and_never_replaced() {
        for stored in [None, Some("  ".to_string())] {
            let err = resolve_storage_master_with(
                None,
                || Ok(stored),
                |_| panic!("a new key must not be stored over locked data"),
                || Err(KeyError::StorageKeyMissing),
            )
            .err()
            .expect("missing key");
            assert!(matches!(err, KeyError::StorageKeyMissing));
        }
    }

    #[test]
    fn restoring_stores_the_key_unless_the_environment_overrides_it() {
        let key = hark_crypto::MasterKey::generate().unwrap();
        let mut stored = None;
        restore_with(Some(" ".into()), &key, |encoded| {
            stored = Some(encoded.to_string());
            Ok(())
        })
        .unwrap();
        assert_eq!(stored.as_deref(), Some(key.to_base64().as_str()));
        let err = restore_with(Some(SENTINEL.into()), &key, |_| {
            panic!("an overridden key must not be replaced")
        })
        .unwrap_err();
        assert!(matches!(err, KeyError::StorageKeyOverridden));
        assert!(!err.to_string().contains(SENTINEL));
    }

    #[test]
    fn corrupt_stored_master_key_fails_closed_without_overwriting_or_leaking() {
        let err = resolve_storage_master_with(
            None,
            || Ok(Some(SENTINEL.to_string())),
            |_| panic!("corrupt key must never be overwritten"),
            || panic!("corrupt key must never regenerate"),
        )
        .err()
        .expect("corrupt stored key must error");
        let rendered = format!("{err} {err:?}");
        assert!(
            !rendered.contains(SENTINEL),
            "error leaked raw key: {rendered}"
        );
    }

    #[test]
    fn legacy_storage_keys_parse_and_reject_malformed_entries() {
        let k1 = hark_crypto::MasterKey::generate().unwrap();
        let k2 = hark_crypto::MasterKey::generate().unwrap();
        let joined = format!(" {} , {} ", *k1.to_base64(), *k2.to_base64());
        assert_eq!(parse_legacy_master_keys(Some(&joined)).unwrap().len(), 2);
        assert!(parse_legacy_master_keys(Some("")).unwrap().is_empty());
        let err = parse_legacy_master_keys(Some(SENTINEL))
            .err()
            .expect("invalid legacy key must fail");
        assert!(!err.to_string().contains(SENTINEL));
    }
}
