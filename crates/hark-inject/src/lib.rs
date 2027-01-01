//! Hark stashes the clipboard, sets and verifies the text, pastes, then
//! restores the clipboard. Clipboard failures before paste trigger typing.
//! Tests exercise the sequence with a fake clipboard. The OS clipboard
//! backends and key synthesis need real hardware.
//!
//! On Linux the key-synthesis backend is chosen by session type: enigo (XTEST)
//! under X11, a uinput virtual keyboard under Wayland, where XTEST does not
//! exist. See `keys.rs` for why that is decided up front rather than by
//! falling back on error.

mod clipboard;
#[cfg(not(any(windows, target_os = "macos")))]
mod clipboard_arboard;
#[cfg(any(target_os = "macos", test))]
mod clipboard_mac;
#[cfg(any(windows, test))]
mod clipboard_win;
mod keys;
mod selection;
#[cfg(target_os = "linux")]
mod uinput_linux;

pub use clipboard::ClipboardError;
#[cfg(target_os = "linux")]
pub use clipboard_arboard::release_x11_clipboard;
#[cfg(target_os = "linux")]
pub use uinput_linux::VIRTUAL_KEYBOARD_NAME;

use thiserror::Error;

/// How transcribed text reaches the cursor. Mirrors `hark-config`'s enum
/// without depending on that crate (the pipeline maps between them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Strategy {
    /// Clipboard paste with typing fallback (fast, default).
    #[default]
    Clipboard,
    /// Character typing only (paste-hostile fields; never touches the
    /// clipboard).
    Type,
}

/// Injection knobs. Delay values have no OS-guaranteed minimum; the defaults
/// are the community rule of thumb, tuned on real hardware (spec §8).
#[derive(Debug, Clone)]
pub struct InjectSettings {
    pub strategy: Strategy,
    pub set_paste_delay_ms: u64,
    pub paste_restore_delay_ms: u64,
    pub clipboard_retries: u32,
}

impl Default for InjectSettings {
    fn default() -> Self {
        InjectSettings {
            strategy: Strategy::Clipboard,
            set_paste_delay_ms: 50,
            paste_restore_delay_ms: 50,
            clipboard_retries: 8,
        }
    }
}

#[derive(Debug, Error)]
pub enum InjectError {
    #[error("clipboard injection failed: {0}")]
    Clipboard(ClipboardError),
    #[error("typing injection failed: {0}")]
    Typing(String),
    #[error("could not read the selected text: {0}")]
    Selection(ClipboardError),
}

/// Inject `text` at the cursor of the foreground app. Empty text is a no-op
/// (an empty transcript must not clobber the clipboard or type anything).
pub fn inject(text: &str, settings: &InjectSettings) -> Result<(), InjectError> {
    if text.is_empty() {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    keys::preflight().map_err(InjectError::Typing)?;
    match settings.strategy {
        Strategy::Type => keys::type_text(text).map_err(InjectError::Typing),
        Strategy::Clipboard => match clipboard::paste_via_clipboard(text, settings) {
            Ok(()) => Ok(()),
            Err(e) if e.should_fallback_to_typing() => {
                log::warn!("clipboard paste failed ({e}); falling back to char typing");
                keys::type_text(text).map_err(InjectError::Typing)
            }
            Err(e) => Err(InjectError::Clipboard(e)),
        },
    }
}

/// The text selected in the foreground app, or `None` when it copied none.
/// Goes through the clipboard whatever the strategy is, and puts the user's
/// own clipboard back. Content is the user's: never log it.
pub fn copy_selection(settings: &InjectSettings) -> Result<Option<String>, InjectError> {
    #[cfg(target_os = "macos")]
    keys::preflight()
        .map_err(ClipboardError::Copy)
        .map_err(InjectError::Selection)?;
    selection::copy(settings).map_err(InjectError::Selection)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_is_a_noop() {
        // Must not touch the clipboard or synthesize keys: succeeds even on
        // a machine with no input synthesis available (this test runner).
        inject("", &InjectSettings::default()).expect("empty inject is Ok");
    }
}
