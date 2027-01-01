//! Clipboard paste path: snapshot -> set -> verify -> Ctrl+V -> restore.
//!
//! The clipboard is a global object: any open can fail with "occupied" while
//! another process holds it, so every operation runs in a bounded retry
//! loop. set -> paste -> restore is a race with no OS-guaranteed timing
//! (pasting immediately after set can paste the OLD content): the tunable
//! delays plus a read-back verify mitigate it; tune on real hardware.
//!
//! See `clipboard_win`, `clipboard_mac` and `clipboard_arboard` for the formats
//! each platform can preserve. Linux leaves image offers intact for the typing
//! fallback and rechecks formats, X11 owner (when available), and text before
//! restoring.

use crate::InjectSettings;
use std::time::Duration;
use thiserror::Error;

/// Maximum total bytes captured per clipboard snapshot (64 MiB). Large enough
/// for high-DPI screenshots and rich documents while capping memory against
/// gigantic delayed-render payloads.
#[cfg_attr(
    not(any(windows, target_os = "macos", target_os = "linux")),
    allow(dead_code)
)]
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
    #[error("copy synthesis failed: {0}")]
    Copy(String),
}

impl ClipboardError {
    /// Whether char-typing is a sensible fallback. True for every
    /// clipboard-side failure (typing does not touch the clipboard); false
    /// when key synthesis itself failed, because typing rides the same
    /// synthesis machinery and would fail the same way.
    pub(crate) fn should_fallback_to_typing(&self) -> bool {
        !matches!(self, ClipboardError::Paste(_) | ClipboardError::Copy(_))
    }
}

/// Platform backend errors normalized for the shared transaction state machine.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub(crate) enum BackendError {
    /// Constructed on Windows, Linux (`arboard`), and unit tests; macOS
    /// `NSPasteboard` has no busy-lock error.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    #[error("clipboard occupied")]
    Occupied,
    #[error("clipboard content not available")]
    ContentNotAvailable,
    #[error("{0}")]
    Other(String),
}

/// Result of snapshotting the clipboard before a temporary dictation paste.
pub(crate) enum SnapshotOutcome<S> {
    /// Clipboard was empty; restore should clear it again.
    Empty,
    /// Clipboard contents were captured and can be restored.
    Saved(S),
    /// Clipboard was non-empty, but no representation could be safely copied
    /// (e.g. exceeded the memory cap or an unreadable delayed-render object).
    /// Abort before mutating so we never clobber what the user copied.
    #[cfg_attr(
        not(any(windows, target_os = "macos", target_os = "linux")),
        allow(dead_code)
    )]
    Uncapturable,
}

/// Run `op` up to `1 + retries` times, retrying only while the clipboard is occupied.
pub(crate) fn with_retries<T>(
    retries: u32,
    mut op: impl FnMut() -> Result<T, BackendError>,
) -> Result<T, (BackendError, u32)> {
    let mut attempts = 0;
    loop {
        attempts += 1;
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => {
                if attempts > retries || !is_occupied(&e) {
                    return Err((e, attempts));
                }
                std::thread::sleep(RETRY_SPACING);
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
    /// immediately after the write. Backends that clear before writing must
    /// roll back a failed replacement while they still own the clipboard.
    fn set_text(
        &mut self,
        text: &str,
        saved: Option<&Self::Snapshot>,
    ) -> Result<Option<Self::Token>, BackendError>;
    /// Read plain text back for post-write verification.
    fn get_text(&mut self) -> Result<String, BackendError>;
    /// Current OS clipboard sequence/change token, used to detect concurrent
    /// user copies during the paste window.
    fn current_token(&mut self) -> Option<Self::Token>;
    /// Restore a previously saved snapshot without duplicating OS history.
    fn restore(&mut self, snapshot: &Self::Snapshot) -> Result<(), BackendError>;
    /// Empty the clipboard (when the pre-paste clipboard was empty).
    fn clear(&mut self) -> Result<(), BackendError>;
    /// Take the saved contents off the clipboard, so that text appearing on it
    /// afterwards can only be a new copy.
    fn make_room(&mut self) -> Result<(), BackendError> {
        self.clear()
    }
    /// Text another app copied after [`Self::make_room`]. `ContentNotAvailable`
    /// until there is some. Unlike [`Self::get_text`], the copy is never Hark's.
    fn copied_text(&mut self) -> Result<String, BackendError> {
        self.get_text()
    }
}

pub(crate) fn clipboard_error((error, attempts): (BackendError, u32)) -> ClipboardError {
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
    match with_retries(retries, || clipboard.get_text()) {
        Ok(text) => Ok(Some(text)),
        Err((BackendError::ContentNotAvailable, _)) => Ok(None),
        Err(error) => Err(clipboard_error(error)),
    }
}

/// Hold the Windows lock or macOS change count from the clear through the
/// write and any rollback. A failed open/clear never authorizes a restore.
#[cfg(any(windows, target_os = "macos", test))]
pub(crate) fn replace_contents<S, Guard>(
    saved: Option<&S>,
    clear: impl FnOnce() -> Result<Guard, BackendError>,
    write: impl FnOnce(&Guard) -> Result<(), BackendError>,
    rollback: impl FnOnce(Guard, &S) -> Result<(), BackendError>,
) -> Result<(), BackendError> {
    let guard = clear()?;
    if let Err(error) = write(&guard) {
        if let Some(snapshot) = saved {
            if let Err(e) = rollback(guard, snapshot) {
                log::warn!("could not roll back failed clipboard replacement: {e}");
            }
        }
        return Err(error);
    }
    Ok(())
}

/// Installed only after replacement succeeds. Drop also covers verification,
/// key-synthesis errors and unwinding; restoration never replaces their cause
/// or turns an already-completed paste into another typing attempt.
struct ClipboardRestore<'a, C: ClipboardAccess> {
    clipboard: &'a mut C,
    stashed: Option<C::Snapshot>,
    expected_token: Option<C::Token>,
    written_text: &'a str,
    retries: u32,
}

impl<C: ClipboardAccess> Drop for ClipboardRestore<'_, C> {
    fn drop(&mut self) {
        // Windows format synthesis can advance the sequence even while our
        // text is intact. arboard has no sequence at all. In either case
        // require a matching read-back before restoring or clearing.
        let unchanged = self
            .expected_token
            .as_ref()
            .is_some_and(|expected| self.clipboard.current_token().as_ref() == Some(expected));
        if !unchanged
            && !matches!(
                read_text(self.clipboard, self.retries),
                Ok(Some(current)) if current == self.written_text
            )
        {
            log::info!("clipboard changed or unreadable during paste; skipping restore");
            return;
        }
        put_back(self.clipboard, self.stashed.as_ref(), self.retries);
    }
}

/// Save what the user has on the clipboard. `None` means it was empty. Data
/// that cannot be preserved is an error, before anything has been touched.
pub(crate) fn stash<C: ClipboardAccess>(
    clipboard: &mut C,
    retries: u32,
) -> Result<Option<C::Snapshot>, ClipboardError> {
    match with_retries(retries, || clipboard.snapshot()).map_err(clipboard_error)? {
        SnapshotOutcome::Empty => Ok(None),
        SnapshotOutcome::Saved(snapshot) => Ok(Some(snapshot)),
        SnapshotOutcome::Uncapturable => Err(ClipboardError::Uncapturable),
    }
}

/// Return the clipboard to what [`stash`] found.
pub(crate) fn put_back<C: ClipboardAccess>(
    clipboard: &mut C,
    stashed: Option<&C::Snapshot>,
    retries: u32,
) {
    let restore = with_retries(retries, || match stashed {
        None => clipboard.clear(),
        Some(snapshot) => clipboard.restore(snapshot),
    });
    if let Err((e, attempts)) = restore {
        log::warn!("could not restore clipboard after {attempts} attempt(s): {e}");
    }
}

/// The platform's clipboard.
pub(crate) fn open() -> Result<impl ClipboardAccess, ClipboardError> {
    #[cfg(windows)]
    let clipboard: Result<_, BackendError> = Ok(crate::clipboard_win::WinClipboard);

    #[cfg(target_os = "macos")]
    let clipboard = crate::clipboard_mac::MacClipboard::new();

    #[cfg(not(any(windows, target_os = "macos")))]
    let clipboard = crate::clipboard_arboard::ArboardClipboard::new();

    clipboard.map_err(|e| ClipboardError::Backend(format!("cannot open clipboard: {e}")))
}

/// The full clipboard paste sequence. I/O glue over native OS clipboard APIs +
/// enigo/uinput: verifiable only on real Windows/macOS/Linux (run-on-real-HW).
pub(crate) fn paste_via_clipboard(
    text: &str,
    settings: &InjectSettings,
) -> Result<(), ClipboardError> {
    paste_with(
        &mut open()?,
        text,
        settings,
        || crate::keys::send(crate::keys::Chord::Paste),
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
    // If the clipboard holds data we cannot safely preserve, bail out before
    // touching it so the caller can fall back to typing.
    let stashed = stash(clipboard, settings.clipboard_retries)?;

    let expected_token = with_retries(settings.clipboard_retries, || {
        clipboard.set_text(text, stashed.as_ref())
    })
    .map_err(clipboard_error)?;
    let restore = ClipboardRestore {
        clipboard,
        stashed,
        expected_token,
        written_text: text,
        retries: settings.clipboard_retries,
    };

    // If a clipboard manager or sync tool interfered with the write,
    // pasting would inject stale content.
    let now = read_text(restore.clipboard, settings.clipboard_retries)?;
    if now.as_deref() != Some(text) {
        return Err(ClipboardError::VerifyMismatch);
    }

    // Let the set settle before pasting (no OS-guaranteed timing).
    wait(Duration::from_millis(settings.set_paste_delay_ms));

    let pasted = send_paste().map_err(ClipboardError::Paste);

    // Even an error may follow a delivered V click (for example, modifier
    // release failed). Let the target read before restoring in either case.
    wait(Duration::from_millis(settings.paste_restore_delay_ms));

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
        tokenless: bool,
        token_override: Option<u32>,
        snapshot_errors: VecDeque<BackendError>,
        read_overrides: VecDeque<Result<String, BackendError>>,
        restore_errors: VecDeque<BackendError>,
        fail_after_clear: bool,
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
                tokenless: false,
                token_override: None,
                snapshot_errors: VecDeque::new(),
                read_overrides: VecDeque::new(),
                restore_errors: VecDeque::new(),
                fail_after_clear: false,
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
            if let Some(err) = self.snapshot_errors.pop_front() {
                return Err(err);
            }
            match &self.state {
                FakeState::Empty => Ok(SnapshotOutcome::Empty),
                FakeState::Uncapturable => Ok(SnapshotOutcome::Uncapturable),
                other => Ok(SnapshotOutcome::Saved(other.clone())),
            }
        }

        fn set_text(
            &mut self,
            text: &str,
            saved: Option<&FakeState>,
        ) -> Result<Option<u32>, BackendError> {
            if self.fail_after_clear {
                replace_contents(
                    saved,
                    || {
                        self.state = FakeState::Empty;
                        Ok(&mut *self)
                    },
                    |_| Err(BackendError::Other("write failed".into())),
                    |clipboard, snapshot| clipboard.restore(snapshot),
                )?;
            }
            self.writes.push(text.to_string());
            self.state = FakeState::Text(text.to_string());
            self.seq += 1;
            Ok((!self.tokenless).then_some(self.seq))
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
            (!self.tokenless).then_some(self.token_override.unwrap_or(self.seq))
        }

        fn restore(&mut self, snapshot: &FakeState) -> Result<(), BackendError> {
            self.restores += 1;
            if let Some(err) = self.restore_errors.pop_front() {
                return Err(err);
            }
            self.state = snapshot.clone();
            self.seq += 1;
            Ok(())
        }

        fn clear(&mut self) -> Result<(), BackendError> {
            self.clears += 1;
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
    fn failed_replacement_after_clear_rolls_back_before_typing() {
        for original in [
            FakeState::Empty,
            FakeState::Binary {
                label: "PNG".into(),
                bytes: vec![1, 2, 3],
            },
        ] {
            let mut clipboard = FakeClipboard::with_state(original.clone());
            clipboard.fail_after_clear = true;
            let error = paste_with(
                &mut clipboard,
                "dictation",
                &transaction_settings(2),
                || panic!("failed replacement must never paste"),
                |_| {},
            )
            .unwrap_err();
            assert_eq!(error, ClipboardError::Backend("write failed".into()));
            assert!(error.should_fallback_to_typing());
            assert_eq!(clipboard.state, original);
            assert_eq!(
                clipboard.restores,
                usize::from(original != FakeState::Empty)
            );
            assert_eq!(clipboard.read_calls, 0);
        }
    }

    #[test]
    fn replacement_distinguishes_failed_open_from_failed_write_and_rollback() {
        let open = replace_contents(
            Some(&()),
            || Err::<(), _>(BackendError::Occupied),
            |_| panic!("no write without a lock"),
            |_, _| panic!("no rollback without mutation"),
        );
        assert_eq!(open, Err(BackendError::Occupied));

        let failure = BackendError::Other("write failed".into());
        let rollback = Cell::new(false);
        let result = replace_contents(
            Some(&()),
            || Ok(42),
            |_| Err(failure.clone()),
            |guard, _| {
                assert_eq!(guard, 42);
                rollback.set(true);
                Err(BackendError::Other("restore failed".into()))
            },
        );
        assert_eq!(result, Err(failure));
        assert!(rollback.get());
    }

    #[test]
    fn busy_stash_is_retried_and_original_text_is_restored() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard
            .snapshot_errors
            .extend([BackendError::Occupied, BackendError::Occupied]);
        let pastes = Cell::new(0);
        let result = paste_with(
            &mut clipboard,
            "dictation",
            &transaction_settings(5),
            || {
                pastes.set(pastes.get() + 1);
                Ok(())
            },
            |_| {},
        );
        assert_eq!(result, Ok(()));
        assert_eq!(clipboard.state, FakeState::Text("old text".into()));
        assert_eq!(clipboard.snapshot_calls, 3);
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
    fn without_a_sequence_number_only_restore_over_our_own_text() {
        for original in [FakeState::Empty, FakeState::Text("old".into())] {
            for (read_back, should_restore) in [
                (Ok("dictation".into()), true),
                (Ok("new copy".into()), false),
                (Err(BackendError::ContentNotAvailable), false),
                (Err(BackendError::Occupied), false),
            ] {
                let mut clipboard = FakeClipboard::with_state(original.clone());
                clipboard.tokenless = true;
                clipboard
                    .read_overrides
                    .extend([Ok("dictation".into()), read_back]);
                paste_with(
                    &mut clipboard,
                    "dictation",
                    &transaction_settings(0),
                    || Ok(()),
                    |_| {},
                )
                .unwrap();
                assert_eq!(
                    clipboard.restores + clipboard.clears,
                    usize::from(should_restore)
                );
            }
        }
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
            .push_back(BackendError::Other("clipboard unavailable".into()));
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
        clipboard.snapshot_errors = VecDeque::from(vec![BackendError::Occupied; 3]);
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
        assert_eq!(clipboard.read_calls, 1);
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
    fn restore_failure_preserves_the_paste_error() {
        let mut clipboard = FakeClipboard::new_text("old text");
        clipboard.restore_errors.push_back(BackendError::Occupied);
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
        clipboard.restore_errors.push_back(BackendError::Occupied);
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

    #[test]
    fn fatal_errors_do_not_retry() {
        let mut calls = 0;
        let fatal = BackendError::Other("clipboard unavailable".into());
        let result = with_retries::<()>(5, || {
            calls += 1;
            Err(fatal.clone())
        });
        assert_eq!(calls, 1);
        assert_eq!(result, Err((fatal, 1)));
    }
}
