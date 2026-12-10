//! Clipboard paste path: snapshot -> set -> verify -> Ctrl+V -> restore.
//!
//! The clipboard is a global object: any open can fail with "occupied" while
//! another process holds it, so every operation runs in a bounded retry
//! loop. set -> paste -> restore is a race with no OS-guaranteed timing
//! (pasting immediately after set can paste the OLD content): the tunable
//! delays plus a read-back verify mitigate it; tune on real hardware.
//!
//! Full-fidelity preservation:
//! - Windows (`clipboard_win`) snapshots and restores all safe HGLOBAL formats
//!   (text, HTML, RTF, PNG/DIB images, CF_HDROP file copies, custom app
//!   formats) and re-empties an originally empty clipboard. Dictated pastes
//!   remain visible in Windows `Win+V` clipboard history; restoration sets
//!   `CanIncludeInClipboardHistory = 0` + `CanUploadToCloudClipboard = 0` so
//!   the restored item puts the user's previous content back on Ctrl+V without
//!   duplicating it in `Win+V`.
//! - macOS (`clipboard_mac`) snapshots and restores every `NSPasteboardItem`
//!   representation and tags restores with `org.nspasteboard.TransientType`.
//! - Linux (`clipboard_arboard`) preserves file lists, HTML+text, plain text,
//!   or empty state via `arboard`, excluding the restore from history.
//! - If the clipboard holds non-empty data that cannot be safely snapshotted,
//!   we abort BEFORE replacing it so the caller falls back to typing instead
//!   of overwriting the user's clipboard.
//! - Before restoring, Windows and macOS compare the OS clipboard sequence /
//!   change count against the value recorded right after our set: if the user
//!   copied something new during the paste window, restoration is skipped so
//!   we never clobber the newer copy.

use crate::InjectSettings;
use std::time::Duration;
use thiserror::Error;

/// Maximum total bytes captured per clipboard snapshot (64 MiB). Large enough
/// for high-DPI screenshots and rich documents while capping memory against
/// gigantic delayed-render payloads.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub(crate) const MAX_SNAPSHOT_BYTES: usize = 64 * 1024 * 1024;

/// Clipboard-path failures, pre-classified so the caller's fallback decision
/// is pure logic (tested) rather than string matching.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ClipboardError {
    #[error("clipboard busy: another process held it through {attempts} attempts")]
    Busy { attempts: u32 },
    #[error("clipboard set did not take (read-back verify mismatched)")]
    VerifyMismatch,
    #[error("clipboard contains non-empty data that could not be safely preserved")]
    Uncapturable,
    #[error("clipboard backend error: {0}")]
    Backend(String),
    #[error("paste synthesis failed: {0}")]
    Paste(String),
}

impl ClipboardError {
    /// Whether char-typing is a sensible fallback. True for every
    /// clipboard-side failure (typing does not touch the clipboard); false
    /// when key synthesis itself failed, because typing rides the same
    /// synthesis machinery and would fail the same way.
    pub(crate) fn should_fallback_to_typing(&self) -> bool {
        !matches!(self, ClipboardError::Paste(_))
    }
}

/// Platform backend errors normalized for the shared transaction state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BackendError {
    /// Constructed on Windows, Linux (`arboard`), and unit tests; macOS
    /// `NSPasteboard` has no busy-lock error.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Occupied,
    ContentNotAvailable,
    Other(String),
}

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BackendError::Occupied => write!(f, "clipboard occupied"),
            BackendError::ContentNotAvailable => write!(f, "clipboard content not available"),
            BackendError::Other(msg) => write!(f, "{msg}"),
        }
    }
}

/// Result of snapshotting the clipboard before a temporary dictation paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SnapshotOutcome<S> {
    /// Clipboard was empty; restore should clear it again.
    Empty,
    /// Clipboard contents were captured and can be restored.
    Saved(S),
    /// Clipboard was non-empty, but no representation could be safely copied
    /// (e.g. exceeded the memory cap or an unreadable delayed-render object).
    /// Abort before mutating so we never clobber what the user copied.
    /// Constructed on Windows, macOS, and unit tests; Linux `arboard` captures
    /// supported formats or reports `Empty`.
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    Uncapturable,
}

/// Run `op` up to `1 + retries` times, sleeping `spacing` between attempts,
/// retrying only while `retryable` says the error is transient.
/// Generic so the policy is unit-testable with closures, no clipboard needed.
pub(crate) fn with_retries<T, E>(
    retries: u32,
    spacing: Duration,
    mut op: impl FnMut() -> Result<T, E>,
    retryable: impl Fn(&E) -> bool,
) -> Result<T, (E, u32)> {
    let mut attempts = 0;
    loop {
        attempts += 1;
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => {
                if attempts > retries || !retryable(&e) {
                    return Err((e, attempts));
                }
                std::thread::sleep(spacing);
            }
        }
    }
}

/// Spacing between clipboard-occupied retries. Short: the holder is usually
/// another app finishing its own copy, gone within milliseconds.
const RETRY_SPACING: Duration = Duration::from_millis(15);

fn is_occupied(e: &BackendError) -> bool {
    matches!(e, BackendError::Occupied)
}

/// The clipboard transaction can be exercised without owning the desktop's
/// real clipboard or synthesizing input in a test runner.
pub(crate) trait ClipboardAccess {
    type Snapshot;
    type Token: PartialEq;

    /// Capture the current clipboard state before mutation.
    fn snapshot(&mut self) -> Result<SnapshotOutcome<Self::Snapshot>, BackendError>;
    /// Place dictated plain text on the clipboard (keeping OS history active
    /// when applicable). Returns an optional OS sequence/change token observed
    /// immediately after the write.
    fn set_text(&mut self, text: &str) -> Result<Option<Self::Token>, BackendError>;
    /// Read plain text back for post-write verification.
    fn get_text(&mut self) -> Result<String, BackendError>;
    /// Current OS clipboard sequence/change token, used to detect concurrent
    /// user copies during the paste window.
    fn current_token(&mut self) -> Option<Self::Token>;
    /// Restore a previously saved snapshot without duplicating OS history.
    fn restore(&mut self, snapshot: &Self::Snapshot) -> Result<(), BackendError>;
    /// Empty the clipboard (when the pre-paste clipboard was empty).
    fn clear(&mut self) -> Result<(), BackendError>;
}

fn clipboard_error((error, attempts): (BackendError, u32)) -> ClipboardError {
    if is_occupied(&error) {
        ClipboardError::Busy { attempts }
    } else {
        ClipboardError::Backend(error.to_string())
    }
}

fn read_text(
    clipboard: &mut impl ClipboardAccess,
    retries: u32,
) -> Result<Option<String>, ClipboardError> {
    match with_retries(retries, RETRY_SPACING, || clipboard.get_text(), is_occupied) {
        Ok(text) => Ok(Some(text)),
        Err((BackendError::ContentNotAvailable, _)) => Ok(None),
        Err(error) => Err(clipboard_error(error)),
    }
}

enum Stashed<S> {
    Empty,
    Saved(S),
}

/// Installed only after replacement succeeds. Drop also covers verification,
/// key-synthesis errors and unwinding; restoration never replaces their cause
/// or turns an already-completed paste into another typing attempt.
struct ClipboardRestore<'a, C: ClipboardAccess> {
    clipboard: &'a mut C,
    stashed: Stashed<C::Snapshot>,
    expected_token: Option<C::Token>,
    written_text: &'a str,
    retries: u32,
}

impl<C: ClipboardAccess> Drop for ClipboardRestore<'_, C> {
    fn drop(&mut self) {
        if let Some(expected) = &self.expected_token {
            if let Some(current) = self.clipboard.current_token() {
                if current != *expected {
                    // On Windows, a target app or Clipboard History (cbdhsvc)
                    // reading synthesized formats (CF_TEXT / CF_OEMTEXT /
                    // CF_LOCALE) can advance the sequence number while the
                    // clipboard still holds our dictated text. Only skip
                    // restore when the clipboard text no longer matches (the
                    // user copied different text or non-text content).
                    let still_ours = matches!(
                        with_retries(
                            self.retries,
                            RETRY_SPACING,
                            || self.clipboard.get_text(),
                            is_occupied,
                        ),
                        Ok(ref current_text) if current_text == self.written_text
                    );
                    if !still_ours {
                        log::info!(
                            "clipboard changed during paste; skipping restore to preserve newer contents"
                        );
                        return;
                    }
                    log::debug!(
                        "clipboard token advanced during paste while text still matched; restoring stashed contents"
                    );
                }
            }
        }
        let restore = match &self.stashed {
            Stashed::Empty => with_retries(
                self.retries,
                RETRY_SPACING,
                || self.clipboard.clear(),
                is_occupied,
            ),
            Stashed::Saved(snapshot) => with_retries(
                self.retries,
                RETRY_SPACING,
                || self.clipboard.restore(snapshot),
                is_occupied,
            ),
        };
        if let Err((e, attempts)) = restore {
            log::warn!("could not restore clipboard after {attempts} attempt(s): {e}");
        }
    }
}

/// The full clipboard paste sequence. I/O glue over native OS clipboard APIs +
/// enigo/uinput: verifiable only on real Windows/macOS/Linux (run-on-real-HW).
pub(crate) fn paste_via_clipboard(
    text: &str,
    settings: &InjectSettings,
) -> Result<(), ClipboardError> {
    #[cfg(windows)]
    let mut clipboard = crate::clipboard_win::WinClipboard;

    #[cfg(target_os = "macos")]
    let mut clipboard = crate::clipboard_mac::MacClipboard::new()
        .map_err(|e| ClipboardError::Backend(format!("cannot open clipboard: {e}")))?;

    #[cfg(not(any(windows, target_os = "macos")))]
    let mut clipboard = crate::clipboard_arboard::ArboardClipboard::new()
        .map_err(|e| ClipboardError::Backend(format!("cannot open clipboard: {e}")))?;

    paste_with(
        &mut clipboard,
        text,
        settings,
        crate::keys::send_paste,
        std::thread::sleep,
    )
}

fn paste_with<C: ClipboardAccess>(
    clipboard: &mut C,
    text: &str,
    settings: &InjectSettings,
    send_paste: impl FnOnce() -> Result<(), String>,
    mut wait: impl FnMut(Duration),
) -> Result<(), ClipboardError> {
    // 1. Snapshot the current clipboard contents across all safe formats.
    //    If it holds data we cannot safely preserve, bail out BEFORE touching
    //    the clipboard so the caller can fall back to typing.
    let stashed = match with_retries(
        settings.clipboard_retries,
        RETRY_SPACING,
        || clipboard.snapshot(),
        is_occupied,
    )
    .map_err(clipboard_error)?
    {
        SnapshotOutcome::Empty => Stashed::Empty,
        SnapshotOutcome::Saved(snapshot) => Stashed::Saved(snapshot),
        SnapshotOutcome::Uncapturable => return Err(ClipboardError::Uncapturable),
    };

    // 2. Set our text, retrying while the clipboard is occupied.
    let expected_token = with_retries(
        settings.clipboard_retries,
        RETRY_SPACING,
        || clipboard.set_text(text),
        is_occupied,
    )
    .map_err(clipboard_error)?;
    let restore = ClipboardRestore {
        clipboard,
        stashed,
        expected_token,
        written_text: text,
        retries: settings.clipboard_retries,
    };

    // 3. Read-back verify: if the set did not take (clipboard managers and
    //    sync tools can interfere), pasting would inject stale content.
    let now = read_text(restore.clipboard, settings.clipboard_retries)?;
    if now.as_deref() != Some(text) {
        return Err(ClipboardError::VerifyMismatch);
    }

    // 4. Let the set settle before pasting (no OS-guaranteed timing).
    wait(Duration::from_millis(settings.set_paste_delay_ms));

    // 5. Synthesize the paste chord.
    let pasted = send_paste().map_err(ClipboardError::Paste);

    // 6. Even an error may follow a delivered V click (for example, modifier
    //    release failed). Let the target read before restoring in either case.
    wait(Duration::from_millis(settings.paste_restore_delay_ms));

    // 7. The guard restores the snapshot (or clears if originally empty) on
    //    this success path and every error after replacement. Restore failure
    //    is only a warning.
    drop(restore);
    pasted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::VecDeque;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum FakeState {
        Empty,
        Text(String),
        Binary { label: String, bytes: Vec<u8> },
        Uncapturable,
    }

    struct FakeClipboard {
        state: FakeState,
        seq: u32,
        token_override: Option<u32>,
        snapshot_errors: VecDeque<Option<BackendError>>,
        read_overrides: VecDeque<Result<String, BackendError>>,
        set_errors: VecDeque<Option<BackendError>>,
        restore_errors: VecDeque<Option<BackendError>>,
        clear_errors: VecDeque<Option<BackendError>>,
        snapshot_calls: usize,
        read_calls: usize,
        writes: Vec<String>,
        restores: usize,
        clears: usize,
    }

    impl FakeClipboard {
        fn with_state(state: FakeState) -> Self {
            Self {
                state,
                seq: 1,
                token_override: None,
                snapshot_errors: VecDeque::new(),
                read_overrides: VecDeque::new(),
                set_errors: VecDeque::new(),
                restore_errors: VecDeque::new(),
                clear_errors: VecDeque::new(),
                snapshot_calls: 0,
                read_calls: 0,
                writes: Vec::new(),
                restores: 0,
                clears: 0,
            }
        }

        fn new_text(text: &str) -> Self {
            Self::with_state(FakeState::Text(text.to_string()))
        }
    }

    impl ClipboardAccess for FakeClipboard {
        type Snapshot = FakeState;
        type Token = u32;

        fn snapshot(&mut self) -> Result<SnapshotOutcome<FakeState>, BackendError> {
            self.snapshot_calls += 1;
            if let Some(Some(err)) = self.snapshot_errors.pop_front() {
                return Err(err);
            }
            match &self.state {
                FakeState::Empty => Ok(SnapshotOutcome::Empty),
                FakeState::Uncapturable => Ok(SnapshotOutcome::Uncapturable),
                other => Ok(SnapshotOutcome::Saved(other.clone())),
            }
        }

        fn set_text(&mut self, text: &str) -> Result<Option<u32>, BackendError> {
            self.writes.push(text.to_string());
            if let Some(Some(err)) = self.set_errors.pop_front() {
                return Err(err);
            }
            self.state = FakeState::Text(text.to_string());
            self.seq += 1;
            Ok(Some(self.seq))
        }

        fn get_text(&mut self) -> Result<String, BackendError> {
            self.read_calls += 1;
            if let Some(result) = self.read_overrides.pop_front() {
                return result;
            }
            match &self.state {
                FakeState::Text(t) => Ok(t.clone()),
                _ => Err(BackendError::ContentNotAvailable),
            }
        }

        fn current_token(&mut self) -> Option<u32> {
            Some(self.token_override.unwrap_or(self.seq))
        }

        fn restore(&mut self, snapshot: &FakeState) -> Result<(), BackendError> {
            self.restores += 1;
            if let Some(Some(err)) = self.restore_errors.pop_front() {
                return Err(err);
            }
            self.state = snapshot.clone();
            self.seq += 1;
            Ok(())
        }

        fn clear(&mut self) -> Result<(), BackendError> {
            self.clears += 1;
            if let Some(Some(err)) = self.clear_errors.pop_front() {
                return Err(err);
            }
            self.state = FakeState::Empty;
            self.seq += 1;
            Ok(())
        }
    }

    fn transaction_settings(retries: u32) -> InjectSettings {
        InjectSettings {
            set_paste_delay_ms: 0,
            paste_restore_delay_ms: 0,
            clipboard_retries: retries,
            ..InjectSettings::default()
        }
    }

    #[test]
    fn busy_stash_is_retried_and_original_text_is_restored() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard
            .snapshot_errors
            .push_back(Some(BackendError::Occupied));
        let pastes = Cell::new(0);
        let result = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(1),
            || {
                pastes.set(pastes.get() + 1);
                Ok(())
            },
            |_| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert_eq!(clipboard.snapshot_calls, 2);
        assert_eq!(clipboard.read_calls, 1);
        assert_eq!(pastes.get(), 1);
    }

    #[test]
    fn non_text_binary_clipboard_is_preserved_across_paste() {
        let image = FakeState::Binary {
            label: "PNG".into(),
            bytes: vec![0x89, 0x50, 0x4E, 0x47, 1, 2, 3],
        };
        let mut clipboard = FakeClipboard::with_state(image.clone());
        let pastes = Cell::new(0);
        let result = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || {
                pastes.set(pastes.get() + 1);
                Ok(())
            },
            |_| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!(clipboard.state, image);
        assert_eq!(clipboard.writes, ["dictation"]);
        assert_eq!(clipboard.restores, 1);
        assert_eq!(pastes.get(), 1);
    }

    #[test]
    fn empty_clipboard_is_cleared_again_after_paste() {
        let mut clipboard = FakeClipboard::with_state(FakeState::Empty);
        let pastes = Cell::new(0);
        let result = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || {
                pastes.set(pastes.get() + 1);
                Ok(())
            },
            |_| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!(clipboard.state, FakeState::Empty);
        assert_eq!(clipboard.writes, ["dictation"]);
        assert_eq!(clipboard.clears, 1);
        assert_eq!(clipboard.restores, 0);
        assert_eq!(pastes.get(), 1);
    }

    #[test]
    fn uncapturable_clipboard_aborts_before_mutation_and_falls_back_to_typing() {
        let mut clipboard = FakeClipboard::with_state(FakeState::Uncapturable);
        let error = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(2),
            || panic!("uncapturable clipboard must never be replaced"),
            |_| {},
        )
        .unwrap_err();
        assert_eq!(error, ClipboardError::Uncapturable);
        assert!(error.should_fallback_to_typing());
        assert_eq!(clipboard.state, FakeState::Uncapturable);
        assert!(clipboard.writes.is_empty());
    }

    #[test]
    fn concurrent_user_copy_during_paste_skips_stale_restore() {
        let mut clipboard = FakeClipboard::new_text("old text");
        // First read_text is the post-write verify; second is drop() confirming
        // whether the clipboard still holds our dictation after a token bump.
        clipboard.token_override = Some(999);
        clipboard
            .read_overrides
            .push_back(Ok("dictation".to_string()));
        clipboard
            .read_overrides
            .push_back(Ok("user copied something else".to_string()));
        let result = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || Ok(()),
            |_| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!(clipboard.restores, 0);
        assert_eq!(clipboard.clears, 0);
    }

    #[test]
    fn concurrent_non_text_copy_during_paste_skips_stale_restore() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard.token_override = Some(999);
        clipboard
            .read_overrides
            .push_back(Ok("dictation".to_string()));
        clipboard
            .read_overrides
            .push_back(Err(BackendError::ContentNotAvailable));
        let result = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || Ok(()),
            |_| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!(clipboard.restores, 0);
        assert_eq!(clipboard.clears, 0);
    }

    #[test]
    fn os_token_bump_with_unchanged_text_still_restores_clipboard() {
        let mut clipboard = FakeClipboard::new_text("old text");
        // Windows Clipboard History / format synthesis can advance the sequence
        // number even though our dictated text is still on the clipboard.
        clipboard.token_override = Some(999);
        let result = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || Ok(()),
            |_| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert_eq!(clipboard.restores, 1);
    }

    #[test]
    fn unreadable_stash_falls_back_without_replacing_clipboard() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard
            .snapshot_errors
            .push_back(Some(BackendError::Other("clipboard unavailable".into())));
        let error = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(2),
            || panic!("an unreadable stash must never reach paste"),
            |_| {},
        )
        .unwrap_err();
        assert!(matches!(error, ClipboardError::Backend(_)));
        assert!(error.should_fallback_to_typing());
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert_eq!(clipboard.snapshot_calls, 1);
        assert!(clipboard.writes.is_empty());
    }

    #[test]
    fn busy_stash_exhausts_its_budget_without_replacing_clipboard() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard.snapshot_errors = (0..3).map(|_| Some(BackendError::Occupied)).collect();
        let error = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(2),
            || panic!("an unreadable stash must never reach paste"),
            |_| {},
        )
        .unwrap_err();
        assert_eq!(error, ClipboardError::Busy { attempts: 3 });
        assert!(error.should_fallback_to_typing());
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert_eq!(clipboard.snapshot_calls, 3);
        assert!(clipboard.writes.is_empty());
    }

    #[test]
    fn busy_verification_is_retried_and_pastes_once() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard
            .read_overrides
            .push_back(Err(BackendError::Occupied));
        let pastes = Cell::new(0);
        let result = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(1),
            || {
                pastes.set(pastes.get() + 1);
                Ok(())
            },
            |_| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert_eq!(clipboard.read_calls, 2);
        assert_eq!(pastes.get(), 1);
    }

    #[test]
    fn failed_verification_restores_before_typing_fallback() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard
            .read_overrides
            .push_back(Err(BackendError::Occupied));
        let error = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || panic!("failed verification must never reach paste"),
            |_| {},
        )
        .unwrap_err();
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert_eq!(error, ClipboardError::Busy { attempts: 1 });
        assert!(error.should_fallback_to_typing());
    }

    #[test]
    fn verification_mismatch_restores_the_stash() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard
            .read_overrides
            .push_back(Ok("mismatched text".into()));
        let error = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || panic!("mismatched verification must never reach paste"),
            |_| {},
        )
        .unwrap_err();
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert_eq!(error, ClipboardError::VerifyMismatch);
        assert!(error.should_fallback_to_typing());
    }

    #[test]
    fn failed_paste_restores_the_stash_without_typing_fallback() {
        let mut clipboard = FakeClipboard::new_text("old text");
        let error = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || Err("key synthesis denied".into()),
            |_| {},
        )
        .unwrap_err();
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert_eq!(error, ClipboardError::Paste("key synthesis denied".into()));
        assert!(!error.should_fallback_to_typing());
    }

    #[test]
    fn restore_failure_preserves_the_paste_error() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard
            .restore_errors
            .push_back(Some(BackendError::Occupied));
        let error = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || Err("key synthesis denied".into()),
            |_| {},
        )
        .unwrap_err();
        assert_eq!(clipboard.writes, ["dictation"]);
        assert_eq!(clipboard.restores, 1);
        assert_eq!(error, ClipboardError::Paste("key synthesis denied".into()));
        assert!(!error.should_fallback_to_typing());
    }

    #[test]
    fn restore_failure_after_success_does_not_trigger_another_insertion() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard
            .restore_errors
            .push_back(Some(BackendError::Occupied));
        let pastes = Cell::new(0);
        let result = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(0),
            || {
                pastes.set(pastes.get() + 1);
                Ok(())
            },
            |_| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!(clipboard.writes, ["dictation"]);
        assert_eq!(clipboard.restores, 1);
        assert_eq!(pastes.get(), 1);
    }

    #[test]
    fn a_paste_error_still_waits_before_restoring_in_case_v_was_emitted() {
        let mut clipboard = FakeClipboard::new_text("old text");
        let settings = InjectSettings {
            set_paste_delay_ms: 23,
            paste_restore_delay_ms: 41,
            ..transaction_settings(0)
        };
        let mut waits = Vec::new();
        let error = paste_with(
            &mut clipboard,
            "dictation",
            &settings,
            || Err("modifier release failed after V click".into()),
            |duration| waits.push(duration),
        )
        .unwrap_err();
        assert_eq!(
            waits,
            [Duration::from_millis(23), Duration::from_millis(41)]
        );
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert!(!error.should_fallback_to_typing());
    }

    #[derive(Debug, PartialEq)]
    enum FakeErr {
        Transient,
        Fatal,
    }

    fn no_sleep_spacing() -> Duration {
        Duration::from_millis(0)
    }

    #[test]
    fn retries_transient_errors_up_to_budget() {
        let calls = Cell::new(0);
        let result: Result<(), (FakeErr, u32)> = with_retries(
            3,
            no_sleep_spacing(),
            || {
                calls.set(calls.get() + 1);
                Err(FakeErr::Transient)
            },
            |e| *e == FakeErr::Transient,
        );
        let (err, attempts) = result.unwrap_err();
        assert_eq!(err, FakeErr::Transient);
        assert_eq!(attempts, 4, "1 initial + 3 retries");
        assert_eq!(calls.get(), 4);
    }

    #[test]
    fn succeeds_mid_retry() {
        let calls = Cell::new(0);
        let result = with_retries(
            5,
            no_sleep_spacing(),
            || {
                calls.set(calls.get() + 1);
                if calls.get() < 3 {
                    Err(FakeErr::Transient)
                } else {
                    Ok(42)
                }
            },
            |e| *e == FakeErr::Transient,
        );
        assert_eq!(result.unwrap(), 42);
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn fatal_errors_do_not_retry() {
        let calls = Cell::new(0);
        let result: Result<(), (FakeErr, u32)> = with_retries(
            5,
            no_sleep_spacing(),
            || {
                calls.set(calls.get() + 1);
                Err(FakeErr::Fatal)
            },
            |e| *e == FakeErr::Transient,
        );
        let (err, attempts) = result.unwrap_err();
        assert_eq!(err, FakeErr::Fatal);
        assert_eq!(attempts, 1, "fatal error must fail immediately");
    }

    #[test]
    fn zero_retries_means_one_attempt() {
        let calls = Cell::new(0);
        let _: Result<(), _> = with_retries(
            0,
            no_sleep_spacing(),
            || {
                calls.set(calls.get() + 1);
                Err::<(), _>(FakeErr::Transient)
            },
            |e| *e == FakeErr::Transient,
        );
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn fallback_decision_per_error_kind() {
        assert!(ClipboardError::Busy { attempts: 9 }.should_fallback_to_typing());
        assert!(ClipboardError::VerifyMismatch.should_fallback_to_typing());
        assert!(ClipboardError::Uncapturable.should_fallback_to_typing());
        assert!(ClipboardError::Backend("x".into()).should_fallback_to_typing());
        // Key synthesis broke: typing rides the same machinery, no fallback.
        assert!(!ClipboardError::Paste("x".into()).should_fallback_to_typing());
    }
}
