//! One-shot failures on real temporary files. Further I/O succeeds, including
//! any accidental retries by Drop.

use super::*;
use crate::MasterKey;
use std::cell::Cell;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    Sync,
    Read(u64),
}

thread_local! {
    static FAIL_ONCE: Cell<Option<Fault>> = const { Cell::new(None) };
}

pub(super) fn check(point: Fault) -> io::Result<()> {
    if FAIL_ONCE.get() == Some(point) {
        FAIL_ONCE.set(None);
        return Err(io::Error::other("simulated disk failure"));
    }
    Ok(())
}

const CHUNK: usize = 1024;

fn key() -> AudioKey {
    MasterKey::generate().unwrap().audio_key(1).unwrap()
}

fn read_back(path: &Path, key: &AudioKey) -> Vec<u8> {
    let mut out = Vec::new();
    ChunkedDecryptReader::open(path, key)
        .unwrap()
        .read_to_end(&mut out)
        .unwrap();
    out
}

#[test]
fn failed_chunk_write_blocks_further_appends_and_close_until_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("me.wav");
    let key = key();
    for explicit_close in [true, false] {
        let mut writer = ChunkedEncryptWriter::create(&path, &key, CHUNK, false).unwrap();
        writer.write_all(&[1; CHUNK]).unwrap();
        // Fail one real write with a read-only handle, then restore write access.
        let writable = std::mem::replace(&mut writer.file, File::open(&path).unwrap());
        assert!(writer.write_all(&[2; CHUNK]).is_err());
        writer.file = writable;
        let before = std::fs::read(&path).unwrap();
        if explicit_close {
            assert!(writer.write_all(&[3]).is_err());
            assert!(writer.flush().is_err());
            assert!(writer.finish().is_err());
        } else {
            drop(writer);
        }
        assert!(std::fs::read(&path).unwrap() == before);
        assert_eq!(
            recover_encrypted_file(&path, &key).unwrap(),
            StreamRecovery::Repaired {
                plaintext_len: CHUNK as u64
            }
        );
        assert!(read_back(&path, &key) == [1; CHUNK]);
    }
}

#[test]
fn sync_failure_after_length_patch_does_not_retry_finish_from_the_header() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("me.wav");
    let key = key();
    let mut writer = ChunkedEncryptWriter::create(&path, &key, CHUNK, true).unwrap();
    let data = [42; CHUNK + 87];
    writer.write_all(&data).unwrap();
    FAIL_ONCE.set(Some(Fault::Sync));
    assert!(matches!(writer.finish(), Err(CryptoError::Io(_))));
    assert!(read_back(&path, &key) == data);
}

// Simulate interruption after the final chunk reached disk but before
// plaintext_len was patched.
fn unpatched_file(path: &Path, key: &AudioKey, data: &[u8]) {
    let mut writer = ChunkedEncryptWriter::create(path, key, CHUNK, false).unwrap();
    writer.write_all(data).unwrap();
    writer.finish().unwrap();
    let mut file = OpenOptions::new().write(true).open(path).unwrap();
    file.seek(SeekFrom::Start(16)).unwrap();
    file.write_all(&OPEN_SENTINEL.to_le_bytes()).unwrap();
}

#[test]
fn a_transient_chunk_read_failure_leaves_the_whole_recording_for_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("me.wav");
    let key = key();
    let data = [7; 3 * CHUNK + 17];
    for idx in [1, 0, 3] {
        unpatched_file(&path, &key, &data);
        let before = std::fs::read(&path).unwrap();
        FAIL_ONCE.set(Some(Fault::Read(idx)));
        let result = recover_encrypted_file(&path, &key);
        assert!(
            std::fs::read(&path).unwrap() == before,
            "modified after read failure at {idx}"
        );
        assert!(matches!(result, Err(CryptoError::Io(_))), "{result:?}");
        assert_eq!(
            recover_encrypted_file(&path, &key).unwrap(),
            StreamRecovery::Repaired {
                plaintext_len: data.len() as u64
            }
        );
        assert!(read_back(&path, &key) == data);
    }
}

#[test]
fn interrupted_header_patch_preserves_a_complete_final_chunk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("me.wav");
    let key = key();
    for len in [31, CHUNK, CHUNK + 75] {
        let data = vec![19; len];
        for written in [0, 1, 4, 7] {
            unpatched_file(&path, &key, &data);
            let mut file = OpenOptions::new().write(true).open(&path).unwrap();
            file.seek(SeekFrom::Start(16)).unwrap();
            file.write_all(&(len as u64).to_le_bytes()[..written])
                .unwrap();
            drop(file);
            assert_eq!(
                recover_encrypted_file(&path, &key).unwrap(),
                StreamRecovery::Repaired {
                    plaintext_len: len as u64
                }
            );
            assert!(read_back(&path, &key) == data);
        }
    }
}

#[test]
fn wrong_key_cannot_erase_an_unpatched_short_recording() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("me.wav");
    let original = key();
    unpatched_file(&path, &original, &[9; 53]);
    let before = std::fs::read(&path).unwrap();
    assert!(matches!(
        recover_encrypted_file(&path, &key()),
        Err(CryptoError::Decrypt)
    ));
    assert!(std::fs::read(&path).unwrap() == before);
    recover_encrypted_file(&path, &original).unwrap();
    assert!(read_back(&path, &original) == [9; 53]);
}
