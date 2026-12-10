//! Linux / non-Windows/macOS clipboard backend over `arboard`.
//!
//! Preserves file lists, HTML+text, plain text, or empty state, and marks
//! restores with `exclude_from_history` on Linux (`x-kde-passwordManagerHint`)
//! so clipboard managers do not duplicate the restored entry.

use crate::clipboard::{BackendError, ClipboardAccess, SnapshotOutcome};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub(crate) enum ArboardSnapshot {
    FileList(Vec<PathBuf>),
    Html { html: String, alt: Option<String> },
    Text(String),
}

pub(crate) struct ArboardClipboard {
    inner: arboard::Clipboard,
}

impl ArboardClipboard {
    pub(crate) fn new() -> Result<Self, BackendError> {
        arboard::Clipboard::new()
            .map(|inner| Self { inner })
            .map_err(map_error)
    }
}

fn map_error(e: arboard::Error) -> BackendError {
    match e {
        arboard::Error::ClipboardOccupied => BackendError::Occupied,
        arboard::Error::ContentNotAvailable => BackendError::ContentNotAvailable,
        other => BackendError::Other(other.to_string()),
    }
}

impl ClipboardAccess for ArboardClipboard {
    type Snapshot = ArboardSnapshot;
    type Token = ();

    fn snapshot(&mut self) -> Result<SnapshotOutcome<ArboardSnapshot>, BackendError> {
        match self.inner.get().file_list() {
            Ok(files) if !files.is_empty() => {
                return Ok(SnapshotOutcome::Saved(ArboardSnapshot::FileList(files)));
            }
            Ok(_) | Err(arboard::Error::ContentNotAvailable) => {}
            Err(e) => return Err(map_error(e)),
        }

        let html = match self.inner.get().html() {
            Ok(h) => Some(h),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(e) => return Err(map_error(e)),
        };

        let text = match self.inner.get_text() {
            Ok(t) => Some(t),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(e) => return Err(map_error(e)),
        };

        match (html, text) {
            (Some(html), alt) => Ok(SnapshotOutcome::Saved(ArboardSnapshot::Html { html, alt })),
            (None, Some(text)) => Ok(SnapshotOutcome::Saved(ArboardSnapshot::Text(text))),
            (None, None) => Ok(SnapshotOutcome::Empty),
        }
    }

    fn set_text(&mut self, text: &str) -> Result<Option<()>, BackendError> {
        self.inner.set_text(text).map(|()| None).map_err(map_error)
    }

    fn get_text(&mut self) -> Result<String, BackendError> {
        self.inner.get_text().map_err(map_error)
    }

    fn current_token(&mut self) -> Option<()> {
        None
    }

    fn restore(&mut self, snapshot: &ArboardSnapshot) -> Result<(), BackendError> {
        #[cfg(target_os = "linux")]
        use arboard::SetExtLinux as _;

        match snapshot {
            ArboardSnapshot::FileList(files) => {
                let set = self.inner.set();
                #[cfg(target_os = "linux")]
                let set = set.exclude_from_history();
                set.file_list(files).map_err(map_error)
            }
            ArboardSnapshot::Html { html, alt } => {
                let set = self.inner.set();
                #[cfg(target_os = "linux")]
                let set = set.exclude_from_history();
                set.html(html.as_str(), alt.as_deref()).map_err(map_error)
            }
            ArboardSnapshot::Text(text) => {
                let set = self.inner.set();
                #[cfg(target_os = "linux")]
                let set = set.exclude_from_history();
                set.text(text).map_err(map_error)
            }
        }
    }

    fn clear(&mut self) -> Result<(), BackendError> {
        self.inner.clear().map_err(map_error)
    }
}
