//! Read the text selected in the focused app: snapshot -> make room -> press
//! the copy chord -> wait for the app's answer -> restore.
//!
//! No platform offers the selection of an arbitrary app any other way that
//! works everywhere, so Hark asks for a copy just as the user would.

use crate::clipboard::{
    clipboard_error, put_back, stash, with_retries, BackendError, ClipboardAccess, ClipboardError,
};
use crate::keys::{send, Chord};
use crate::InjectSettings;
use std::time::Duration;

/// Spacing between looks at the clipboard while the app answers.
const POLL: Duration = Duration::from_millis(20);
/// How long the app gets. Nothing announces "there was nothing to copy", so
/// this is also how long Hark takes to say that no text is selected.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(1);

/// `None` when the app copied no text: nothing is selected, or the selection
/// is not text. The user's own clipboard is back either way.
pub(crate) fn copy(settings: &InjectSettings) -> Result<Option<String>, ClipboardError> {
    copy_with(
        &mut crate::clipboard::open()?,
        settings,
        || send(Chord::Copy),
        std::thread::sleep,
    )
}

/// Drop also covers a failed keystroke and unwinding.
struct PutBack<'a, C: ClipboardAccess> {
    clipboard: &'a mut C,
    stashed: Option<C::Snapshot>,
    retries: u32,
}

impl<C: ClipboardAccess> Drop for PutBack<'_, C> {
    fn drop(&mut self) {
        // No "did it change?" check as after a paste: the whole point of this
        // transaction is that another app changes it.
        put_back(self.clipboard, self.stashed.as_ref(), self.retries);
    }
}

fn copy_with<C: ClipboardAccess>(
    clipboard: &mut C,
    settings: &InjectSettings,
    send_copy: impl FnOnce() -> Result<(), String>,
    mut wait: impl FnMut(Duration),
) -> Result<Option<String>, ClipboardError> {
    let retries = settings.clipboard_retries;
    let stashed = stash(clipboard, retries)?;
    with_retries(retries, || clipboard.make_room()).map_err(clipboard_error)?;
    let held = PutBack {
        clipboard,
        stashed,
        retries,
    };

    if let Err(error) = send_copy() {
        // The app may still have received the copy (a failed modifier release
        // comes after it). Let it finish, or it would overwrite the restore.
        wait(Duration::from_millis(settings.paste_restore_delay_ms));
        return Err(ClipboardError::Copy(error));
    }
    for _ in 0..ANSWER_TIMEOUT.as_millis() / POLL.as_millis() {
        wait(POLL);
        match held.clipboard.copied_text() {
            Ok(text) if !text.is_empty() => return Ok(Some(text)),
            // Not yet, or the app is writing it right now.
            Ok(_) | Err(BackendError::ContentNotAvailable | BackendError::Occupied) => {}
            Err(error) => return Err(clipboard_error((error, 1))),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::SnapshotOutcome;
    use std::collections::VecDeque;

    #[derive(Debug, Clone, PartialEq)]
    enum Contents {
        Empty,
        Text(String),
        Image,
        Protected,
    }

    fn text(value: &str) -> Contents {
        Contents::Text(value.into())
    }

    /// A clipboard whose focused app answers the copy chord after some looks.
    struct FakeClipboard {
        now: Contents,
        answers: VecDeque<Result<Contents, BackendError>>,
        busy_clears: u32,
        writes: u32,
    }

    impl FakeClipboard {
        fn holding(now: Contents) -> Self {
            Self {
                now,
                answers: VecDeque::new(),
                busy_clears: 0,
                writes: 0,
            }
        }
    }

    impl ClipboardAccess for FakeClipboard {
        type Snapshot = Contents;
        type Token = ();

        fn snapshot(&mut self) -> Result<SnapshotOutcome<Contents>, BackendError> {
            Ok(match &self.now {
                Contents::Empty => SnapshotOutcome::Empty,
                Contents::Protected => SnapshotOutcome::Uncapturable,
                other => SnapshotOutcome::Saved(other.clone()),
            })
        }
        fn set_text(&mut self, _: &str, _: Option<&Contents>) -> Result<Option<()>, BackendError> {
            panic!("reading the selection never writes text")
        }
        fn get_text(&mut self) -> Result<String, BackendError> {
            match self.answers.pop_front() {
                Some(Ok(contents)) => self.now = contents,
                Some(Err(error)) => return Err(error),
                None => {}
            }
            match &self.now {
                Contents::Text(text) => Ok(text.clone()),
                _ => Err(BackendError::ContentNotAvailable),
            }
        }
        fn current_token(&mut self) -> Option<()> {
            None
        }
        fn restore(&mut self, snapshot: &Contents) -> Result<(), BackendError> {
            self.writes += 1;
            self.now = snapshot.clone();
            Ok(())
        }
        fn clear(&mut self) -> Result<(), BackendError> {
            if self.busy_clears > 0 {
                self.busy_clears -= 1;
                return Err(BackendError::Occupied);
            }
            self.writes += 1;
            self.now = Contents::Empty;
            Ok(())
        }
    }

    fn settings(retries: u32) -> InjectSettings {
        InjectSettings {
            clipboard_retries: retries,
            ..InjectSettings::default()
        }
    }

    #[test]
    fn a_selection_is_read_and_the_users_clipboard_comes_back() {
        for original in [Contents::Empty, text("mine"), Contents::Image] {
            let mut clipboard = FakeClipboard::holding(original.clone());
            clipboard.busy_clears = 1;
            clipboard.answers = [
                Ok(Contents::Empty),
                Err(BackendError::Occupied),
                Ok(text("")),
                Ok(text("selected")),
            ]
            .into();
            let read = copy_with(&mut clipboard, &settings(1), || Ok(()), |_| {});
            assert_eq!(read, Ok(Some("selected".into())));
            assert_eq!(clipboard.now, original);
        }
    }

    #[test]
    fn what_was_already_on_the_clipboard_is_never_taken_for_the_selection() {
        let mut clipboard = FakeClipboard::holding(text("mine"));
        let mut waited = Duration::ZERO;
        let read = copy_with(&mut clipboard, &settings(0), || Ok(()), |d| waited += d);
        assert_eq!(read, Ok(None));
        assert_eq!(waited, ANSWER_TIMEOUT);
        assert_eq!(clipboard.now, text("mine"));
    }

    #[test]
    fn a_selected_picture_is_no_text_and_does_not_stay_behind() {
        let mut clipboard = FakeClipboard::holding(text("mine"));
        clipboard.answers = [Ok(Contents::Image)].into();
        let read = copy_with(&mut clipboard, &settings(0), || Ok(()), |_| {});
        assert_eq!(read, Ok(None));
        assert_eq!(clipboard.now, text("mine"));
    }

    #[test]
    fn a_failure_restores_what_was_there() {
        let broken = || BackendError::Other("clipboard unavailable".into());
        let mut clipboard = FakeClipboard::holding(text("mine"));
        clipboard.answers = [Err(broken())].into();
        let read = copy_with(&mut clipboard, &settings(0), || Ok(()), |_| {});
        assert_eq!(
            read,
            Err(ClipboardError::Backend("clipboard unavailable".into()))
        );
        assert_eq!(clipboard.now, text("mine"));

        let mut waits = 0;
        let read = copy_with(
            &mut clipboard,
            &settings(0),
            || Err("denied".into()),
            |_| waits += 1,
        );
        assert_eq!(read, Err(ClipboardError::Copy("denied".into())));
        assert_eq!(
            waits, 1,
            "a copy that did arrive must land before the restore"
        );
        assert_eq!(clipboard.now, text("mine"));
    }

    #[test]
    fn contents_that_cannot_be_saved_are_left_alone() {
        let mut clipboard = FakeClipboard::holding(Contents::Protected);
        let read = copy_with(
            &mut clipboard,
            &settings(0),
            || panic!("never copy over data Hark cannot put back"),
            |_| {},
        );
        assert_eq!(read, Err(ClipboardError::Uncapturable));
        assert_eq!(clipboard.writes, 0);

        let mut clipboard = FakeClipboard::holding(text("mine"));
        clipboard.busy_clears = 1;
        let read = copy_with(
            &mut clipboard,
            &settings(0),
            || panic!("the old text would be read as the selection"),
            |_| {},
        );
        assert_eq!(read, Err(ClipboardError::Busy { attempts: 1 }));
        assert_eq!(clipboard.now, text("mine"));
        assert_eq!(clipboard.writes, 0);
    }
}
