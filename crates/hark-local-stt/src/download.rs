//! Streaming, resumable model download.
//!
//! Three properties are load-bearing and easy to get wrong:
//!
//! 1. **Stream to disk.** The encoder is 652 MB. `Response::bytes()` (what
//!    `hark-update` does for its small installer) would buffer all of it in
//!    RAM first.
//! 2. **Limit silence, not the whole transfer.** On reqwest's blocking client
//!    the client-level timeout applies to the wait for headers and then to
//!    each read, so it only fires when the server goes quiet. A request-level
//!    `.timeout()` replaces it with one deadline for the entire body, which
//!    leaves a silent server unnoticed until then. Never set one here.
//! 3. **Resume, don't restart.** Partial files are kept as `<name>.part` and
//!    continued with a `Range:` request, so a cancelled or dropped download
//!    does not throw away 600 MB of progress.

use crate::error::LocalSttError;
use crate::model::{part_path, ModelFile, ModelSpec};
use hark_crypto::{mldsa::sha512_file_hex, CryptoError};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod transport;

/// Minimum wall time between progress callbacks. The UI repaints on each one,
/// so an unthrottled callback would spend more time painting than downloading.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// Download progress across the whole model, not just the current file.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub current_file: &'static str,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        (self.done_bytes as f64 / self.total_bytes as f64) as f32
    }
}

/// Check installed files against their pinned digests and fetch only missing
/// or damaged files, resuming partials. Each replacement is verified before
/// it takes the installed file's place.
///
/// `client`'s own timeout is the stall limit: how long the server may send
/// nothing before this returns `Err(Stalled)`.
///
/// Cancel stops the writer even while waiting for headers or body data.
/// `.part` files are kept so the next call can continue where this one stopped.
pub fn download(
    spec: &'static ModelSpec,
    dir: &Path,
    client: &reqwest::blocking::Client,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<(), LocalSttError> {
    std::fs::create_dir_all(dir).map_err(|source| LocalSttError::Io {
        path: dir.display().to_string(),
        source,
    })?;

    let total = spec.total_bytes();
    // Bytes already accounted for by files completed in earlier iterations.
    let mut base = 0u64;

    for file in spec.files {
        check_cancel(cancel)?;
        let final_path = dir.join(file.name);
        // Recheck on the worker, never during Settings' cheap status query.
        // A later retry can reuse every already repaired file, even after a
        // restart, without trusting size alone or saving a separate marker.
        let verified = std::fs::metadata(&final_path)
            .is_ok_and(|m| m.is_file() && m.len() == file.bytes)
            && digest(&final_path)? == file.sha512;
        check_cancel(cancel)?;
        if !verified {
            let part = part_path(&final_path);
            fetch_one(spec, file, &part, client, cancel, base, on_progress)?;
            // Cancellation during verification also leaves a resumable file.
            check_cancel(cancel)?;
            std::fs::rename(&part, &final_path).map_err(|source| LocalSttError::Io {
                path: final_path.display().to_string(),
                source,
            })?;
        }
        base += file.bytes;
        on_progress(Progress {
            done_bytes: base,
            total_bytes: total,
            current_file: file.name,
        });
    }

    log::info!(
        "local model {} verified ({} bytes across {} files)",
        spec.id,
        total,
        spec.files.len()
    );
    Ok(())
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), LocalSttError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(LocalSttError::Cancelled);
    }
    Ok(())
}

/// Return only once `<name>.part` is complete and verified.
fn fetch_one(
    spec: &'static ModelSpec,
    file: &'static ModelFile,
    part: &Path,
    client: &reqwest::blocking::Client,
    cancel: &AtomicBool,
    base: u64,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<(), LocalSttError> {
    let total = spec.total_bytes();
    let io_err = |source| LocalSttError::Io {
        path: part.display().to_string(),
        source,
    };

    // A failed rename can leave a complete download. Recheck the digest
    // before promotion, even when the last run already verified it.
    let have = match std::fs::metadata(part) {
        Ok(m) if m.len() < file.bytes => m.len(),
        Ok(m) if m.len() == file.bytes => match verify_part(part, file) {
            Err(LocalSttError::Checksum { .. }) => 0,
            result => return result,
        },
        Ok(_) => {
            std::fs::remove_file(part).map_err(io_err)?;
            0
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(io_err(e)),
    };

    check_cancel(cancel)?;
    let mut request = client
        .get(spec.url_for(file))
        // Identity encoding: a compressed transfer makes Content-Length
        // disagree with the bytes we write, which breaks resume arithmetic.
        .header(reqwest::header::ACCEPT_ENCODING, "identity");
    if have > 0 {
        request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }

    let (status, body) = transport::start(request, file, cancel)?;
    // 206 honored our Range; a 200 means the server ignored it and is sending
    // the whole file, so the partial must be discarded rather than appended to.
    let resuming = have > 0 && status.as_u16() == 206;
    if have > 0 && !resuming {
        log::warn!(
            "{} ignored our Range request; restarting the file from zero",
            file.name
        );
    }

    let mut sink = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(!resuming)
        .open(part)
        .map_err(io_err)?;
    let mut written = if resuming {
        sink.seek(SeekFrom::End(0)).map_err(io_err)?
    } else {
        0
    };

    let mut last_report = Instant::now();
    loop {
        let chunk = transport::receive(&body, file, cancel)?;
        if chunk.is_empty() {
            break;
        }
        sink.write_all(&chunk).map_err(io_err)?;
        written += chunk.len() as u64;

        if last_report.elapsed() >= PROGRESS_EVERY {
            last_report = Instant::now();
            on_progress(Progress {
                done_bytes: base + written,
                total_bytes: total,
                current_file: file.name,
            });
        }
    }
    drop(sink);

    if written != file.bytes {
        let _ = std::fs::remove_file(part);
        return Err(LocalSttError::Http {
            file: file.name.to_string(),
            detail: format!("expected {} bytes, received {written}", file.bytes),
        });
    }
    verify_part(part, file)
}

/// Hash without modifying the file, including when it is already installed.
fn digest(path: &Path) -> Result<String, LocalSttError> {
    sha512_file_hex(path).map_err(|err| LocalSttError::Io {
        path: path.display().to_string(),
        source: match err {
            CryptoError::Io(source) => source,
            other => std::io::Error::other(other),
        },
    })
}

/// Only delete a corrupt staging file. Never delete an installed file to
/// make room for a repair that might fail or be cancelled.
fn verify_part(path: &Path, file: &ModelFile) -> Result<(), LocalSttError> {
    let expected = file.sha512;
    let actual = digest(path)?;
    if actual != expected {
        let _ = std::fs::remove_file(path);
        return Err(LocalSttError::Checksum {
            file: file.name.to_string(),
            expected: expected.to_string(),
            actual,
        });
    }
    Ok(())
}

/// Delete a downloaded model, reclaiming its disk. Missing files are not an
/// error: the point is that nothing is left afterward.
pub fn remove(dir: &Path) -> Result<(), LocalSttError> {
    let io_err = |source| LocalSttError::Io {
        path: dir.display().to_string(),
        source,
    };
    if !dir.try_exists().map_err(io_err)? {
        return Ok(());
    }
    std::fs::remove_dir_all(dir).map_err(io_err)
}

#[cfg(test)]
mod stall_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PARAKEET_V3_INT8;

    #[test]
    fn fraction_is_bounded_and_handles_an_empty_total() {
        let p = |d, t| Progress {
            done_bytes: d,
            total_bytes: t,
            current_file: "model",
        };
        assert_eq!(p(0, 100).fraction(), 0.0);
        assert_eq!(p(50, 100).fraction(), 0.5);
        assert_eq!(p(100, 100).fraction(), 1.0);
        // No division by zero before the spec is known.
        assert_eq!(p(0, 0).fraction(), 0.0);
    }

    #[test]
    fn fraction_stays_precise_at_model_scale() {
        // Rounding both byte counts to f32 before division would put the
        // result two representable steps below 1.0 instead of one.
        let p = Progress {
            done_bytes: 670_478_732,
            total_bytes: 670_478_772,
            current_file: "model",
        };
        assert_eq!(p.fraction(), 1.0_f32.next_down());
    }

    #[test]
    fn verify_deletes_a_file_whose_hash_does_not_match() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("encoder.int8.onnx.part");
        std::fs::write(&p, b"corrupt").unwrap();
        let f = ModelFile {
            name: "encoder.int8.onnx",
            bytes: 7,
            sha512: "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
        };
        let err = verify_part(&p, &f).expect_err("a hash mismatch must be an error");
        assert!(matches!(err, LocalSttError::Checksum { .. }));
        assert!(
            !p.exists(),
            "corrupt bytes must be deleted, else every resume re-fails"
        );
    }

    #[test]
    fn verify_accepts_the_real_sha512_of_known_content() {
        // sha512("abc"), the NIST FIPS 180-4 test vector.
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        std::fs::write(&p, b"abc").unwrap();
        let f = ModelFile {
            name: "f",
            bytes: 3,
            sha512: "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
        };
        assert!(verify_part(&p, &f).is_ok());
    }

    #[test]
    fn remove_is_idempotent_on_a_missing_directory() {
        let d = tempfile::tempdir().unwrap();
        let missing = d.path().join("never-created");
        assert!(remove(&missing).is_ok());
    }

    #[test]
    fn remove_deletes_a_populated_model_directory() {
        let d = tempfile::tempdir().unwrap();
        let model = d.path().join("parakeet");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(model.join("encoder.int8.onnx"), b"x").unwrap();
        remove(&model).unwrap();
        assert!(!model.exists());
    }

    #[test]
    fn an_already_cancelled_download_writes_nothing_and_reports_cancelled() {
        // The cancel flag is checked before the first read, so a download
        // cancelled between click and thread start does no network work.
        let d = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(true);
        let client = reqwest::blocking::Client::builder().build().unwrap();
        let mut seen = Vec::new();
        let err = download(&PARAKEET_V3_INT8, d.path(), &client, &cancel, &mut |p| {
            seen.push(p.done_bytes)
        })
        .expect_err("a pre-cancelled download must not succeed");
        assert!(matches!(err, LocalSttError::Cancelled));
    }
}
