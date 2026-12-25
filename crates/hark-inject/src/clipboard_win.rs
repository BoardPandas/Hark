//! Full-fidelity Windows clipboard snapshot/restore over Win32 DataExchange.
//!
//! Pure format-filtering and prioritization logic lives outside `#[cfg(windows)]`
//! so every non-Windows CI leg also tests the Windows format safety rules.

#[cfg(windows)]
use crate::clipboard::{
    replace_contents, BackendError, ClipboardAccess, SnapshotOutcome, MAX_SNAPSHOT_BYTES,
};

/// Standard Win32 clipboard format IDs (kept as plain u32 constants so the
/// pure format filter compiles and tests on every target).
const FMT_TEXT: u32 = 1;
const FMT_BITMAP: u32 = 2;
const FMT_METAFILEPICT: u32 = 3;
const FMT_OEMTEXT: u32 = 7;
const FMT_DIB: u32 = 8;
const FMT_PALETTE: u32 = 9;
const FMT_UNICODETEXT: u32 = 13;
const FMT_ENHMETAFILE: u32 = 14;
const FMT_HDROP: u32 = 15;
const FMT_LOCALE: u32 = 16;
const FMT_DIBV5: u32 = 17;
const FMT_OWNERDISPLAY: u32 = 0x0080;
const FMT_DSPTEXT: u32 = 0x0081;
const FMT_DSPBITMAP: u32 = 0x0082;
const FMT_DSPMETAFILEPICT: u32 = 0x0083;
const FMT_DSPENHMETAFILE: u32 = 0x008E;
const FMT_PRIVATEFIRST: u32 = 0x0200;
const FMT_PRIVATELAST: u32 = 0x02FF;
const FMT_GDIOBJFIRST: u32 = 0x0300;
const FMT_GDIOBJLAST: u32 = 0x03FF;

/// Returns true if a standard Win32 format carries a GDI/private/display handle
/// rather than an `HGLOBAL` memory block. Calling `GlobalLock` on these crashes
/// or reads invalid memory.
fn is_non_hglobal_standard_format(fmt: u32) -> bool {
    matches!(
        fmt,
        FMT_BITMAP
            | FMT_METAFILEPICT
            | FMT_PALETTE
            | FMT_ENHMETAFILE
            | FMT_OWNERDISPLAY
            | FMT_DSPTEXT
            | FMT_DSPBITMAP
            | FMT_DSPMETAFILEPICT
            | FMT_DSPENHMETAFILE
            | FMT_PRIVATEFIRST..=FMT_PRIVATELAST
            | FMT_GDIOBJFIRST..=FMT_GDIOBJLAST
    )
}

// A presence-only opt-out can have no readable HGLOBAL. Do not attempt to
// reconstruct it or risk publishing its associated data without the marker.
fn has_privacy_marker(raw: &[(u32, Option<String>)]) -> bool {
    raw.iter().any(|(_, name)| {
        name.as_deref().is_some_and(|name| {
            name.eq_ignore_ascii_case("ExcludeClipboardContentFromMonitorProcessing")
                || name.eq_ignore_ascii_case("Clipboard Viewer Ignore")
        })
    })
}

/// Registered formats that either hold live COM/OLE pointers (unsafe to dump
/// and re-inject via raw `SetClipboardData`) or control Windows clipboard
/// history (which we manage explicitly on restore).
fn is_skipped_registered_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "dataobject"
            | "ole private data"
            | "dataobjectattributes"
            | "dataobjectattributesrequiringelevation"
            | "excludeclipboardcontentfrommonitorprocessing"
            | "canincludeinclipboardhistory"
            | "canuploadtocloudclipboard"
            | "clipboard viewer ignore"
    )
}

/// High-value formats read first against the byte cap so text, images, files,
/// HTML, and RTF are preserved even if an app also posted a massive custom blob.
fn is_high_priority_format(fmt: u32, name: Option<&str>) -> bool {
    if matches!(
        fmt,
        FMT_UNICODETEXT | FMT_TEXT | FMT_OEMTEXT | FMT_LOCALE | FMT_HDROP | FMT_DIBV5 | FMT_DIB
    ) {
        return true;
    }
    name.is_some_and(|n| {
        let lower = n.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "png" | "html format" | "rich text format" | "preferred dropeffect"
        )
    })
}

/// Planned format to capture: original enumeration index is preserved so we
/// can restore formats in the exact priority order the source app wrote them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlannedFormat {
    id: u32,
    order: usize,
    high_priority: bool,
}

/// Filter and prioritize an enumerated list of `(format_id, registered_name)`
/// pairs into the ordered list of safe `HGLOBAL` formats to snapshot.
///
/// - Skips GDI/private/display handles (`CF_BITMAP`, `CF_ENHMETAFILE`, etc.).
///   Windows auto-synthesizes `CF_DIB`/`CF_DIBV5` from `CF_BITMAP`, and
///   auto-synthesizes `CF_BITMAP` back when we restore `CF_DIB`/`CF_DIBV5`.
/// - Skips OLE internal COM wrappers (`DataObject`, `Ole Private Data`, ...).
/// - Skips Windows clipboard-history policy tags (managed on restore).
/// - Avoids forcing synthesized text copies (`CF_TEXT`/`CF_OEMTEXT`) when
///   `CF_UNICODETEXT` is already present.
/// - Deduplicates `CF_DIB` / `CF_DIBV5` by keeping whichever appeared first
///   (native formats precede synthesized formats in `EnumClipboardFormats`).
fn plan_win_snapshot(raw: &[(u32, Option<String>)]) -> Vec<PlannedFormat> {
    let has_unicode = raw.iter().any(|(fmt, _)| *fmt == FMT_UNICODETEXT);
    let mut kept_dib = false;
    let mut planned = Vec::with_capacity(raw.len());

    for (order, (fmt, name)) in raw.iter().enumerate() {
        let fmt = *fmt;
        if is_non_hglobal_standard_format(fmt) {
            continue;
        }
        if name.as_deref().is_some_and(is_skipped_registered_name) {
            continue;
        }
        if has_unicode && matches!(fmt, FMT_TEXT | FMT_OEMTEXT) {
            continue;
        }
        if matches!(fmt, FMT_DIB | FMT_DIBV5) {
            if kept_dib {
                continue;
            }
            kept_dib = true;
        }
        planned.push(PlannedFormat {
            id: fmt,
            order,
            high_priority: is_high_priority_format(fmt, name.as_deref()),
        });
    }

    // Read high-priority formats first so the byte cap cannot starve them,
    // preserving relative enumeration order within each tier.
    planned.sort_by_key(|p| (!p.high_priority, p.order));
    planned
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::ptr::copy_nonoverlapping;
    use windows::core::w;
    use windows::Win32::Foundation::{
        GetLastError, GlobalFree, SetLastError, ERROR_SUCCESS, HANDLE, HGLOBAL,
    };
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
        GetClipboardFormatNameW, GetClipboardSequenceNumber, OpenClipboard,
        RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };

    /// Snapshot of all captured HGLOBAL formats, in their original enumeration
    /// order so apps see the same preferred format ordering after restore.
    pub(crate) struct WinSnapshot {
        formats: Vec<(u32, Vec<u8>)>,
    }

    pub(crate) struct WinClipboard;

    /// RAII lock around `OpenClipboard(None)` / `CloseClipboard()`.
    struct ClipboardLock;

    impl ClipboardLock {
        fn open() -> Result<Self, BackendError> {
            // SAFETY: null owner window is valid for read and non-delayed-render
            // writes (the same pattern arboard / clipboard-win uses).
            unsafe { OpenClipboard(None) }.map_err(|_| BackendError::Occupied)?;
            Ok(Self)
        }

        fn open_and_clear() -> Result<Self, BackendError> {
            let lock = Self::open()?;
            unsafe { EmptyClipboard() }
                .map_err(|e| BackendError::Other(format!("EmptyClipboard failed: {e}")))?;
            Ok(lock)
        }

        // Both normal restoration and rollback start with an empty clipboard.
        // Keep the original lock until all formats and policy flags are set.
        fn restore(&self, snapshot: &WinSnapshot) -> Result<(), BackendError> {
            let mut restored = 0usize;
            for (fmt, bytes) in &snapshot.formats {
                match write_format_bytes(self, *fmt, bytes) {
                    Ok(()) => restored += 1,
                    Err(e) => log::warn!("could not restore clipboard format {fmt}: {e}"),
                }
            }
            if restored == 0 {
                return Err(BackendError::Other(
                    "none of the stashed clipboard formats could be restored".into(),
                ));
            }
            exclude_restore_from_history(self);
            Ok(())
        }
    }

    impl Drop for ClipboardLock {
        fn drop(&mut self) {
            // SAFETY: matches the successful OpenClipboard in `open()`.
            let _ = unsafe { CloseClipboard() };
        }
    }

    /// RAII guard guaranteeing `GlobalUnlock` runs even on panic.
    struct GlobalUnlockGuard(HGLOBAL);

    impl Drop for GlobalUnlockGuard {
        fn drop(&mut self) {
            // SAFETY: matches the successful `GlobalLock` on `self.0`.
            let _ = unsafe { GlobalUnlock(self.0) };
        }
    }

    fn registered_format_name(fmt: u32) -> Option<String> {
        if fmt < 0xC000 {
            return None;
        }
        let mut buf = [0u16; 256];
        // SAFETY: `buf` is valid writable UTF-16 storage.
        let len = unsafe { GetClipboardFormatNameW(fmt, &mut buf) };
        if len <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }

    fn enumerate_formats(
        _lock: &ClipboardLock,
    ) -> Result<Vec<(u32, Option<String>)>, BackendError> {
        let mut formats = Vec::new();
        let mut current = 0u32;
        loop {
            // Clear thread-local LastError before calling EnumClipboardFormats:
            // a 0 return means end-of-list ONLY when GetLastError() == ERROR_SUCCESS.
            unsafe { SetLastError(ERROR_SUCCESS) };
            let next = unsafe { EnumClipboardFormats(current) };
            if next == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_SUCCESS {
                    return Err(BackendError::Other(format!(
                        "EnumClipboardFormats failed (win32 error {})",
                        err.0
                    )));
                }
                break;
            }
            formats.push((next, registered_format_name(next)));
            current = next;
        }
        Ok(formats)
    }

    fn read_format_bytes(_lock: &ClipboardLock, fmt: u32, budget: usize) -> Option<Vec<u8>> {
        // SAFETY: clipboard is open via `_lock`. Handle belongs to the OS; we
        // copy immediately and never free or leave it locked.
        let handle = unsafe { GetClipboardData(fmt) }.ok()?;
        let hglobal = HGLOBAL(handle.0);
        let size = unsafe { GlobalSize(hglobal) };
        if size == 0 || size > budget {
            if size > budget {
                log::debug!(
                    "clipboard snapshot: skipping format {fmt} ({size} bytes exceeds remaining budget)"
                );
            }
            return None;
        }
        let ptr = unsafe { GlobalLock(hglobal) };
        if ptr.is_null() {
            return None;
        }
        let _unlock = GlobalUnlockGuard(hglobal);
        // SAFETY: `ptr` is locked for at least `size` bytes while `_unlock` is alive.
        let slice = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) };
        Some(slice.to_vec())
    }

    struct PreparedFormat(HGLOBAL);

    impl PreparedFormat {
        fn new(bytes: &[u8]) -> Result<Self, BackendError> {
            // SAFETY: GMEM_MOVEABLE is required for clipboard data. Keep
            // ownership until SetClipboardData accepts the unlocked block.
            let block = Self(
                unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }
                    .map_err(|e| BackendError::Other(format!("GlobalAlloc failed: {e}")))?,
            );
            let ptr = unsafe { GlobalLock(block.0) };
            if ptr.is_null() {
                return Err(BackendError::Other("GlobalLock failed".into()));
            }
            unsafe {
                copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
                let _ = GlobalUnlock(block.0);
            }
            Ok(block)
        }

        fn publish(self, _lock: &ClipboardLock, fmt: u32) -> Result<(), BackendError> {
            // SAFETY: clipboard is open. On success Windows owns the block.
            unsafe { SetClipboardData(fmt, Some(HANDLE(self.0 .0))) }
                .map_err(|e| BackendError::Other(format!("SetClipboardData({fmt}) failed: {e}")))?;
            std::mem::forget(self);
            Ok(())
        }
    }

    impl Drop for PreparedFormat {
        fn drop(&mut self) {
            // SAFETY: only an unpublished allocation reaches Drop.
            let _ = unsafe { GlobalFree(Some(self.0)) };
        }
    }

    fn write_format_bytes(
        lock: &ClipboardLock,
        fmt: u32,
        bytes: &[u8],
    ) -> Result<(), BackendError> {
        PreparedFormat::new(bytes)?.publish(lock, fmt)
    }

    /// Tag a restored clipboard write so Windows places the user's previous
    /// content back on the active clipboard (Ctrl+V works normally) without
    /// duplicating it in `Win+V` history or re-uploading to Cloud Clipboard.
    fn exclude_restore_from_history(lock: &ClipboardLock) {
        let zero = 0u32.to_ne_bytes();
        for name in [
            w!("CanIncludeInClipboardHistory"),
            w!("CanUploadToCloudClipboard"),
        ] {
            let fmt = unsafe { RegisterClipboardFormatW(name) };
            if fmt != 0 {
                if let Err(e) = write_format_bytes(lock, fmt, &zero) {
                    log::debug!("could not set restore history flag ({fmt}): {e}");
                }
            }
        }
    }

    impl ClipboardAccess for WinClipboard {
        type Snapshot = WinSnapshot;
        type Token = u32;

        fn snapshot(&mut self) -> Result<SnapshotOutcome<WinSnapshot>, BackendError> {
            let lock = ClipboardLock::open()?;
            let raw = enumerate_formats(&lock)?;
            if raw.is_empty() {
                return Ok(SnapshotOutcome::Empty);
            }
            if has_privacy_marker(&raw) {
                return Ok(SnapshotOutcome::Uncapturable);
            }

            let planned = plan_win_snapshot(&raw);
            let mut remaining = MAX_SNAPSHOT_BYTES;
            let mut captured: Vec<(usize, u32, Vec<u8>)> = Vec::with_capacity(planned.len());
            for item in planned {
                if remaining == 0 {
                    break;
                }
                if let Some(bytes) = read_format_bytes(&lock, item.id, remaining) {
                    remaining = remaining.saturating_sub(bytes.len());
                    captured.push((item.order, item.id, bytes));
                }
            }

            if captured.is_empty() {
                return Ok(SnapshotOutcome::Uncapturable);
            }

            // Restore in the source application's original enumeration order.
            captured.sort_by_key(|(order, _, _)| *order);
            let formats = captured
                .into_iter()
                .map(|(_, id, bytes)| (id, bytes))
                .collect();
            Ok(SnapshotOutcome::Saved(WinSnapshot { formats }))
        }

        fn set_text(
            &mut self,
            text: &str,
            saved: Option<&WinSnapshot>,
        ) -> Result<Option<u32>, BackendError> {
            let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes: Vec<u8> = utf16.iter().flat_map(|u| u.to_le_bytes()).collect();
            let pending = PreparedFormat::new(&bytes)?;
            // Intentionally omit CanIncludeInClipboardHistory = 0 here so
            // dictated pastes remain available in Windows `Win+V` history.
            replace_contents(
                saved,
                ClipboardLock::open_and_clear,
                |lock| pending.publish(lock, FMT_UNICODETEXT),
                |lock, snapshot| lock.restore(snapshot),
            )?;

            // Close the clipboard BEFORE reading GetClipboardSequenceNumber():
            // on Windows, CloseClipboard() itself commits the session and can
            // increment the sequence number after SetClipboardData().
            let seq = unsafe { GetClipboardSequenceNumber() };
            Ok(Some(seq))
        }

        fn get_text(&mut self) -> Result<String, BackendError> {
            let _lock = ClipboardLock::open()?;
            let handle = unsafe { GetClipboardData(FMT_UNICODETEXT) }
                .map_err(|_| BackendError::ContentNotAvailable)?;
            let hglobal = HGLOBAL(handle.0);
            let byte_len = unsafe { GlobalSize(hglobal) };
            if byte_len < 2 {
                return Err(BackendError::ContentNotAvailable);
            }
            let ptr = unsafe { GlobalLock(hglobal) };
            if ptr.is_null() {
                return Err(BackendError::Other(
                    "GlobalLock failed during verify".into(),
                ));
            }
            let _unlock = GlobalUnlockGuard(hglobal);
            let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), byte_len) };
            let mut units = Vec::with_capacity(byte_len / 2);
            for &chunk in bytes.as_chunks::<2>().0 {
                let u = u16::from_le_bytes(chunk);
                if u == 0 {
                    break;
                }
                units.push(u);
            }
            Ok(String::from_utf16_lossy(&units))
        }

        fn current_token(&mut self) -> Option<u32> {
            // Pure getter; does not require opening the clipboard.
            Some(unsafe { GetClipboardSequenceNumber() })
        }

        fn restore(&mut self, snapshot: &WinSnapshot) -> Result<(), BackendError> {
            ClipboardLock::open_and_clear()?.restore(snapshot)
        }

        fn clear(&mut self) -> Result<(), BackendError> {
            ClipboardLock::open_and_clear().map(drop)
        }
    }
}

#[cfg(windows)]
pub(crate) use native::WinClipboard;

#[cfg(test)]
mod tests {
    use super::*;

    fn reg(id: u32, name: &str) -> (u32, Option<String>) {
        (id, Some(name.to_string()))
    }

    fn std_fmt(id: u32) -> (u32, Option<String>) {
        (id, None)
    }

    #[test]
    fn privacy_opt_out_protects_the_entire_selection_even_with_readable_text() {
        for marker in [
            "ExcludeClipboardContentFromMonitorProcessing",
            "Clipboard Viewer Ignore",
            "CLIPBOARD VIEWER IGNORE",
        ] {
            assert!(has_privacy_marker(&[
                std_fmt(FMT_UNICODETEXT),
                reg(0xC000, marker)
            ]));
        }
        assert!(!has_privacy_marker(&[
            std_fmt(FMT_UNICODETEXT),
            reg(0xC001, "CanIncludeInClipboardHistory"),
            reg(0xC002, "CanUploadToCloudClipboard"),
        ]));
    }

    #[test]
    fn skips_gdi_handles_ole_internals_and_history_policy_tags() {
        let raw = vec![
            reg(0xC009, "DataObject"),
            std_fmt(FMT_BITMAP),
            std_fmt(FMT_ENHMETAFILE),
            std_fmt(FMT_PALETTE),
            std_fmt(FMT_METAFILEPICT),
            std_fmt(FMT_OWNERDISPLAY),
            std_fmt(FMT_GDIOBJFIRST + 1),
            std_fmt(FMT_PRIVATEFIRST + 2),
            reg(0xC013, "Ole Private Data"),
            reg(0xC020, "DataObjectAttributes"),
            reg(0xC021, "DataObjectAttributesRequiringElevation"),
            reg(0xC030, "CanIncludeInClipboardHistory"),
            reg(0xC031, "CanUploadToCloudClipboard"),
            reg(0xC032, "ExcludeClipboardContentFromMonitorProcessing"),
            reg(0xC040, "PNG"),
            std_fmt(FMT_UNICODETEXT),
        ];
        let planned = plan_win_snapshot(&raw);
        let ids: Vec<u32> = planned.iter().map(|p| p.id).collect();
        assert_eq!(ids, vec![0xC040, FMT_UNICODETEXT]);
    }

    #[test]
    fn skips_synthesized_ansi_text_when_unicode_is_present() {
        let raw = vec![
            std_fmt(FMT_UNICODETEXT),
            std_fmt(FMT_LOCALE),
            std_fmt(FMT_TEXT),
            std_fmt(FMT_OEMTEXT),
        ];
        let ids: Vec<u32> = plan_win_snapshot(&raw).iter().map(|p| p.id).collect();
        assert_eq!(ids, vec![FMT_UNICODETEXT, FMT_LOCALE]);
    }

    #[test]
    fn keeps_ansi_text_when_unicode_is_absent() {
        let raw = vec![std_fmt(FMT_TEXT), std_fmt(FMT_OEMTEXT)];
        let ids: Vec<u32> = plan_win_snapshot(&raw).iter().map(|p| p.id).collect();
        assert_eq!(ids, vec![FMT_TEXT, FMT_OEMTEXT]);
    }

    #[test]
    fn deduplicates_dib_and_dibv5_keeping_whichever_came_first() {
        let raw_v5_first = vec![reg(0xC040, "PNG"), std_fmt(FMT_DIBV5), std_fmt(FMT_DIB)];
        let ids: Vec<u32> = plan_win_snapshot(&raw_v5_first)
            .iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(ids, vec![0xC040, FMT_DIBV5]);

        let raw_dib_first = vec![std_fmt(FMT_DIB), std_fmt(FMT_DIBV5)];
        let ids: Vec<u32> = plan_win_snapshot(&raw_dib_first)
            .iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(ids, vec![FMT_DIB]);
    }

    #[test]
    fn prioritizes_core_formats_before_custom_blobs_while_recording_original_order() {
        let raw = vec![
            reg(0xC100, "CustomHugeAppBlob"),
            reg(0xC041, "HTML Format"),
            std_fmt(FMT_HDROP),
            reg(0xC101, "vscode-editor-data"),
        ];
        let planned = plan_win_snapshot(&raw);
        let read_order: Vec<u32> = planned.iter().map(|p| p.id).collect();
        assert_eq!(read_order, vec![0xC041, FMT_HDROP, 0xC100, 0xC101]);
        // Sorting back by `order` reproduces the source app's exact order.
        let mut restore_order = planned;
        restore_order.sort_by_key(|p| p.order);
        let restored_ids: Vec<u32> = restore_order.iter().map(|p| p.id).collect();
        assert_eq!(restored_ids, vec![0xC100, 0xC041, FMT_HDROP, 0xC101]);
    }
}
