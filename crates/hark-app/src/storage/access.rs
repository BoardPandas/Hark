//! Getting into encrypted storage: opening the database at startup, and the
//! recovery key that opens it again when the keychain entry is gone (a reset,
//! a new computer, a cleared keychain).
//!
//! The recovery key is the storage master key itself. It is written to a file
//! only when the user asks, and never reaches a log line or an error message.

use super::{spawn, StorageHandle};
use hark_crypto::{MasterKey, StorageKeys};
use hark_keychain::KeyError;
use hark_store::KeyFit;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

/// The OS keychain under the name people know it by.
pub const KEYCHAIN: &str = if cfg!(windows) {
    "Windows Credential Manager"
} else if cfg!(target_os = "macos") {
    "the macOS Keychain"
} else {
    "your desktop's keyring"
};

fn database() -> Result<PathBuf, String> {
    hark_config::default_data_dir()
        .map(|dir| dir.join("hark.db"))
        .ok_or_else(|| "No OS data directory found; history and stats are disabled.".to_string())
}

/// Open the encrypted history database and start the storage worker. Failure
/// (missing data dir, unavailable OS keychain, or wrong storage key) disables
/// history/stats for the session without silently falling back to plaintext
/// and never blocks dictation itself.
pub fn open(ctx: &egui::Context) -> (Option<StorageHandle>, Option<String>) {
    match try_open(ctx) {
        Ok(handle) => (Some(handle), None),
        Err(detail) => {
            log::error!("{detail}");
            (None, Some(detail))
        }
    }
}

fn try_open(ctx: &egui::Context) -> Result<StorageHandle, String> {
    let path = database()?;
    let keys = keys_for(
        &path,
        hark_keychain::resolve_existing_storage_keys,
        hark_keychain::resolve_or_create_storage_keys,
    )?;
    let handle = spawn(&path, &keys, ctx.clone())
        .map_err(|e| format!("Cannot open the history database: {e}"))?;
    log::info!("history database (AES-256-GCM): {}", path.display());
    Ok(handle)
}

/// The keys to open `path` with. A new key is made only when there is nothing
/// encrypted yet: for an existing database it could never work, and storing it
/// would hide that the real one is missing.
fn keys_for(
    path: &Path,
    existing: impl FnOnce() -> Result<StorageKeys, KeyError>,
    or_create: impl FnOnce() -> Result<StorageKeys, KeyError>,
) -> Result<StorageKeys, String> {
    let locked = hark_store::is_encrypted(path)
        .map_err(|e| format!("Cannot open the history database: {e}"))?;
    let keys = match if locked { existing() } else { or_create() } {
        Ok(keys) => keys,
        Err(KeyError::StorageKeyMissing) => {
            return Err(locked_message(
                &format!("its key is missing from {KEYCHAIN}"),
                path,
            ))
        }
        Err(e) => return Err(format!("Cannot read the local storage encryption key: {e}")),
    };
    if locked
        && matches!(
            hark_store::key_fit(path, keys.store()),
            Ok(KeyFit::WrongKey)
        )
    {
        return Err(locked_message(
            &format!("the key in {KEYCHAIN} does not match it"),
            path,
        ));
    }
    Ok(keys)
}

fn locked_message(why: &str, path: &Path) -> String {
    format!(
        "Your saved history is locked because {why}. Enter your recovery key in Settings → \
         Privacy. Without one, close Hark and move {} elsewhere to start a new history.",
        path.display()
    )
}

/// The text of the file the user keeps. The key is on a line of its own, and
/// [`parse_recovery_key`] also accepts the whole file.
pub fn recovery_file(key: &MasterKey, saved_on: &str) -> Zeroizing<String> {
    let key = key.to_base64();
    Zeroizing::new(format!(
        "Hark recovery key, saved {saved_on}\n\
         \n\
         {}\n\
         \n\
         Keep this private. Anyone with this key and a copy of your Hark data can read\n\
         your dictation history, meeting transcripts and recordings.\n\
         \n\
         To use it: in Hark, open Settings > Privacy, paste the key and choose Unlock.\n\
         \n\
         Moving to a new computer: close Hark on both, copy hark.db and the meetings\n\
         folder from Hark's data folder to the same place on the new computer, then\n\
         open Hark there and enter this key.\n",
        *key
    ))
}

/// Find the key in what the user pasted: the key alone, or the saved file.
fn parse_recovery_key(pasted: &str) -> Option<MasterKey> {
    pasted
        .split_whitespace()
        .find_map(|word| MasterKey::from_base64(word).ok())
}

/// Write the recovery key where the user chose. Runs on a worker thread.
pub fn save_recovery_key(path: &Path) -> Result<(), String> {
    let key = hark_keychain::storage_master_key().map_err(|e| e.to_string())?;
    let today = jiff::tz::TimeZone::system()
        .to_datetime(jiff::Timestamp::now())
        .date()
        .to_string();
    write_recovery_file(
        path,
        hark_config::default_data_dir(),
        &recovery_file(&key, &today),
    )
}

fn write_recovery_file(path: &Path, data: Option<PathBuf>, text: &str) -> Result<(), String> {
    // Beside the data it unlocks, the key is lost with it and protects nothing.
    let parent = path.parent().and_then(|dir| dir.canonicalize().ok());
    let data = data.and_then(|dir| dir.canonicalize().ok());
    if let (Some(parent), Some(data)) = (parent, data) {
        if parent.starts_with(data) {
            return Err("Choose a folder outside Hark's own data folder.".to_string());
        }
    }
    crate::ui::meetings::write_private_file(path, text.as_bytes())
        .map_err(|e| format!("Could not save the recovery key: {e}"))
}

/// Store the pasted recovery key, once it is proven to open the database.
/// The stored key is left alone otherwise.
pub fn restore_recovery_key(pasted: &str) -> Result<(), String> {
    restore_with(&database()?, pasted, |key| {
        hark_keychain::restore_storage_master_key(key).map_err(|e| e.to_string())
    })
}

fn restore_with(
    path: &Path,
    pasted: &str,
    store: impl FnOnce(&MasterKey) -> Result<(), String>,
) -> Result<(), String> {
    let key = parse_recovery_key(pasted)
        .ok_or("That is not a Hark recovery key. Paste the whole line from the saved file.")?;
    let keys = StorageKeys::from_master(&key, &[]).map_err(|e| e.to_string())?;
    match hark_store::key_fit(path, keys.store()) {
        Ok(KeyFit::Opens) => store(&key),
        Ok(KeyFit::WrongKey) => Err("This recovery key is for a different Hark history.".into()),
        Ok(KeyFit::Unlocked) => Err("There is no locked history on this computer.".into()),
        Err(e) => Err(format!("Cannot check the key against your history: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(key: &MasterKey) -> StorageKeys {
        StorageKeys::from_master(key, &[]).unwrap()
    }

    fn locked_db(dir: &tempfile::TempDir) -> (PathBuf, MasterKey) {
        let path = dir.path().join("hark.db");
        let key = MasterKey::generate().unwrap();
        drop(hark_store::Store::open_encrypted(&path, keys(&key).store()).unwrap());
        (path, key)
    }

    #[test]
    fn a_saved_recovery_file_unlocks_its_own_history() {
        let dir = tempfile::tempdir().unwrap();
        let (path, key) = locked_db(&dir);
        let file = recovery_file(&key, "2026-12-31");
        // A single-line text field turns the file's line breaks into spaces.
        for pasted in [
            file.to_string(),
            file.replace('\n', " "),
            key.to_base64().to_string(),
        ] {
            let mut stored = None;
            restore_with(&path, &pasted, |key| {
                stored = Some(key.to_base64());
                Ok(())
            })
            .unwrap();
            assert_eq!(stored, Some(key.to_base64()));
        }
    }

    #[test]
    fn a_key_that_does_not_open_the_history_never_replaces_the_stored_one() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = locked_db(&dir);
        let other = MasterKey::generate().unwrap().to_base64();
        let refuse = |_: &MasterKey| -> Result<(), String> { panic!("must not be stored") };
        for (db, pasted, expected) in [
            (path.clone(), other.as_str(), "different Hark history"),
            (path.clone(), "hunter2", "not a Hark recovery key"),
            (path, "", "not a Hark recovery key"),
            (
                dir.path().join("absent.db"),
                other.as_str(),
                "no locked history",
            ),
        ] {
            let error = restore_with(&db, pasted, refuse).unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains(other.as_str()));
        }
    }

    #[test]
    fn a_new_key_is_made_only_when_nothing_is_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let fresh = || Ok(keys(&MasterKey::generate().unwrap()));
        let missing = || Err(KeyError::StorageKeyMissing);
        assert!(keys_for(&dir.path().join("hark.db"), || panic!("no data yet"), fresh).is_ok());

        let (path, key) = locked_db(&dir);
        let never = || -> Result<StorageKeys, KeyError> { panic!("must not make a key") };
        let error = keys_for(&path, missing, never).err().unwrap();
        assert!(error.contains("missing from"), "{error}");
        assert!(error.contains("Settings → Privacy"), "{error}");
        let error = keys_for(&path, fresh, never).err().unwrap();
        assert!(error.contains("does not match"), "{error}");
        assert!(keys_for(&path, || Ok(keys(&key)), never).is_ok());
    }

    #[test]
    fn the_recovery_file_is_refused_inside_the_data_it_unlocks() {
        let data = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let nested = data.path().join("meetings");
        std::fs::create_dir(&nested).unwrap();
        for dir in [data.path(), nested.as_path()] {
            let target = dir.join("key.txt");
            assert!(write_recovery_file(&target, Some(data.path().into()), "k").is_err());
            assert!(!target.exists());
        }
        let target = outside.path().join("key.txt");
        write_recovery_file(&target, Some(data.path().into()), "k").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "k");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
