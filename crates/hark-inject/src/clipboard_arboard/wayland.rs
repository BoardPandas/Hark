//! Wayland transfers are pipes owned by another process. Read to EOF with
//! one deadline for the whole snapshot, including owners that trickle bytes.
//! No detached worker can keep a stalled transfer alive after fallback.

use super::offer::{Offer, TEMPORARY_TEXT};
use super::BackendError;
use crate::clipboard::MAX_SNAPSHOT_BYTES;
use std::ffi::{c_int, c_short, c_ulong};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};
use wl_clipboard_rs::{copy, paste};

const TRANSFER_TIMEOUT: Duration = Duration::from_millis(500);
pub(super) type Snapshot = Vec<(String, Vec<u8>)>;

pub(super) fn snapshot(offer: &Offer) -> Result<Snapshot, BackendError> {
    let deadline = Instant::now() + TRANSFER_TIMEOUT;
    let mut remaining = MAX_SNAPSHOT_BYTES;
    let mut saved = Vec::new();
    // Keep the actual bytes, including URI escaping and alternative text.
    // A failed transfer must never degrade a richer offer to plain text.
    for format in offer.supported_formats() {
        let bytes = receive(format, remaining, deadline)?;
        remaining -= bytes.len();
        saved.push((format.to_owned(), bytes));
    }
    Ok(saved)
}

fn receive(format: &str, limit: usize, deadline: Instant) -> Result<Vec<u8>, BackendError> {
    let (pipe, _) = paste::get_contents(
        paste::ClipboardType::Regular,
        paste::Seat::Unspecified,
        paste::MimeType::Specific(format),
    )
    .map_err(|_| BackendError::ContentNotAvailable)?;
    read_pipe(pipe, limit, deadline)
}

fn read_pipe(
    mut pipe: impl Read + AsRawFd,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<u8>, BackendError> {
    // Linux poll(2). This is a private, single-reader pipe, so bytes cannot
    // be consumed between a readiness notification and the following read.
    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, count: c_ulong, timeout_ms: c_int) -> c_int;
    }
    const POLLIN: c_short = 1;
    const POLLHUP: c_short = 0x10;
    let mut fd = PollFd {
        fd: pipe.as_raw_fd(),
        events: POLLIN,
        revents: 0,
    };
    let mut bytes = Vec::new();
    let mut chunk = [0; 8192];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(BackendError::Other(
                "Wayland clipboard transfer timed out".into(),
            ));
        }
        let timeout_ms = remaining.as_millis().clamp(1, c_int::MAX as u128) as c_int;
        // SAFETY: fd is writable storage for exactly one Linux pollfd, and
        // pipe owns the descriptor for the duration of the call.
        let ready = unsafe { poll(&mut fd, 1, timeout_ms) };
        if ready == 0
            || (ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted)
        {
            continue;
        }
        if ready < 0 || fd.revents & (POLLIN | POLLHUP) == 0 {
            return Err(BackendError::ContentNotAvailable);
        }
        match pipe.read(&mut chunk) {
            Ok(0) => return Ok(bytes),
            Ok(n) if n <= limit - bytes.len() => bytes.extend_from_slice(&chunk[..n]),
            Ok(_) => {
                return Err(BackendError::Other(
                    "Wayland clipboard exceeds snapshot limit".into(),
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(BackendError::ContentNotAvailable),
        }
    }
}

pub(super) fn set_text(text: &str) -> Result<(), BackendError> {
    // Do not replace a snapshot with text that our own verification and
    // restore reads would have to reject as too large.
    if text.len() > MAX_SNAPSHOT_BYTES {
        return Err(BackendError::Other(
            "text exceeds Wayland clipboard limit".into(),
        ));
    }
    // wl-clipboard-rs also offers the standard plain text aliases for a
    // text/* source. The extra target identifies our temporary selection.
    copy::Options::new()
        .copy(
            copy::Source::Bytes(text.as_bytes().into()),
            copy::MimeType::Specific(TEMPORARY_TEXT.into()),
        )
        .map_err(|_| BackendError::Other("cannot set Wayland clipboard".into()))
}

pub(super) fn get_text() -> Result<String, BackendError> {
    let bytes = receive(
        "text/plain;charset=utf-8",
        MAX_SNAPSHOT_BYTES,
        Instant::now() + TRANSFER_TIMEOUT,
    )?;
    String::from_utf8(bytes).map_err(|_| BackendError::ContentNotAvailable)
}

pub(super) fn restore(saved: &Snapshot) -> Result<(), BackendError> {
    let sources = saved
        .iter()
        .map(|(format, bytes)| copy::MimeSource {
            source: copy::Source::Bytes(bytes.as_slice().into()),
            mime_type: copy::MimeType::Specific(format.clone()),
        })
        .collect();
    let mut options = copy::Options::new();
    options
        .sensitive(true)
        .omit_additional_text_mime_types(true);
    options
        .copy_multi(sources)
        .map_err(|_| BackendError::Other("cannot restore Wayland clipboard".into()))
}

pub(super) fn clear() -> Result<(), BackendError> {
    copy::clear(copy::ClipboardType::Regular, copy::Seat::All)
        .map_err(|_| BackendError::Other("cannot clear Wayland clipboard".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn never_accepts_a_partial_transfer_or_waits_for_a_stalled_writer() {
        for prefix in [&b""[..], b"partial"] {
            // A socket pair lets us wait for peer closure. A concurrent fork
            // can briefly retain a descriptor until exec, so an immediate
            // pipe write can succeed even after the reader has been dropped.
            let (reader, mut writer) = std::os::unix::net::UnixStream::pair().unwrap();
            writer
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            writer.write_all(prefix).unwrap();
            let result = read_pipe(reader, 100, Instant::now() + Duration::from_millis(10));
            assert_eq!(
                result,
                Err(BackendError::Other(
                    "Wayland clipboard transfer timed out".into()
                ))
            );
            // The peer may still have unread input if its deadline elapsed
            // before the first poll. In that case Linux reports a reset.
            match writer.read(&mut [0]) {
                Ok(0) => {}
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
                other => panic!("clipboard reader did not close: {other:?}"),
            }
        }
    }

    #[test]
    fn reads_through_hangup_and_rejects_an_oversized_or_expired_transfer() {
        let read = |limit, deadline| {
            let (reader, mut writer) = io::pipe().unwrap();
            writer.write_all(b"data").unwrap();
            drop(writer);
            read_pipe(reader, limit, deadline)
        };
        assert_eq!(read(4, Instant::now() + TRANSFER_TIMEOUT).unwrap(), b"data");
        assert!(read(3, Instant::now() + TRANSFER_TIMEOUT).is_err());
        assert!(read(4, Instant::now()).is_err());
    }
}
