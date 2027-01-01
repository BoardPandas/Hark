//! Checking a database's encryption state, and whether a key opens it, without
//! migrating or changing anything. A recovery key must be proven against the
//! database before it replaces the stored one.

use crate::{crypto, StoreError, BUSY_TIMEOUT};
use hark_crypto::aead::KeyRing;
use hark_crypto::CryptoError;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// How a storage key relates to the database on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFit {
    /// No database, or one that was never encrypted: any key will do.
    Unlocked,
    Opens,
    WrongKey,
}

/// Whether the database at `path` holds encrypted data. False when there is
/// no database yet.
pub fn is_encrypted(path: &Path) -> Result<bool, StoreError> {
    match open_existing(path)? {
        Some(conn) => crypto::sentinel(&conn).map(|s| s.is_some()),
        None => Ok(false),
    }
}

pub fn key_fit(path: &Path, ring: &KeyRing) -> Result<KeyFit, StoreError> {
    let Some(conn) = open_existing(path)? else {
        return Ok(KeyFit::Unlocked);
    };
    let Some(sentinel) = crypto::sentinel(&conn)? else {
        return Ok(KeyFit::Unlocked);
    };
    match crypto::opens(ring, &sentinel) {
        Ok(true) => Ok(KeyFit::Opens),
        Ok(false) | Err(StoreError::Crypto(CryptoError::Decrypt)) => Ok(KeyFit::WrongKey),
        Err(e) => Err(e),
    }
}

/// Read-write without CREATE: a read-only connection cannot always open a WAL
/// database, and a missing file must stay missing.
fn open_existing(path: &Path) -> Result<Option<Connection>, StoreError> {
    let open_error = |source| StoreError::Open {
        path: path.display().to_string(),
        source,
    };
    match path.try_exists() {
        Ok(true) => {}
        Ok(false) => return Ok(None),
        Err(e) => {
            return Err(StoreError::Inspect {
                path: path.display().to_string(),
                source: e,
            })
        }
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(open_error)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(Some(conn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;
    use hark_crypto::MasterKey;

    fn ring(key: &MasterKey) -> KeyRing {
        KeyRing::from_master_keys(key, &[]).unwrap()
    }

    #[test]
    fn a_missing_database_is_unlocked_and_is_not_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hark.db");
        let key = ring(&MasterKey::generate().unwrap());
        assert!(!is_encrypted(&path).unwrap());
        assert_eq!(key_fit(&path, &key).unwrap(), KeyFit::Unlocked);
        assert!(!path.exists());
    }

    #[test]
    fn only_the_key_that_encrypted_a_database_opens_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hark.db");
        let (right, wrong) = (
            ring(&MasterKey::generate().unwrap()),
            ring(&MasterKey::generate().unwrap()),
        );
        drop(Store::open_encrypted(&path, &right).unwrap());
        assert!(is_encrypted(&path).unwrap());
        assert_eq!(key_fit(&path, &right).unwrap(), KeyFit::Opens);
        assert_eq!(key_fit(&path, &wrong).unwrap(), KeyFit::WrongKey);
        // Trying the wrong key must not have disturbed the right one.
        assert!(Store::open_encrypted(&path, &right).is_ok());
    }

    #[test]
    fn plaintext_and_pre_encryption_databases_accept_any_key() {
        let dir = tempfile::tempdir().unwrap();
        let key = ring(&MasterKey::generate().unwrap());
        let plain = dir.path().join("plain.db");
        drop(Store::open(&plain).unwrap());
        // Older than migration 009, so there is no store_meta table at all.
        let old = dir.path().join("old.db");
        Connection::open(&old)
            .unwrap()
            .execute_batch("CREATE TABLE entries (id INTEGER)")
            .unwrap();
        for path in [plain, old] {
            assert!(!is_encrypted(&path).unwrap());
            assert_eq!(key_fit(&path, &key).unwrap(), KeyFit::Unlocked);
        }
    }

    #[test]
    fn a_file_that_is_not_a_database_is_an_error_not_a_fresh_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hark.db");
        std::fs::write(&path, [7u8; 8192]).unwrap();
        assert!(is_encrypted(&path).is_err());
    }
}
