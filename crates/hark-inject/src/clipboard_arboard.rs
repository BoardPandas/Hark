//! Linux / non-Windows/macOS clipboard backend over `arboard`.
//!
//! Preserves file lists, HTML+text, plain text, or empty state, and marks
//! restores with `exclude_from_history` on Linux (`x-kde-passwordManagerHint`)
//! so clipboard managers do not duplicate the restored entry. Linux image
//! offers stay with their original owner, including mixed image/text copies.

#[cfg(target_os = "linux")]
mod offer;

use crate::clipboard::{BackendError, ClipboardAccess, SnapshotOutcome};
use std::path::PathBuf;

pub(crate) enum ArboardSnapshot {
    FileList(Vec<PathBuf>),
    Html { html: String, alt: Option<String> },
    Text(String),
}

pub(crate) struct ArboardClipboard {
    inner: arboard::Clipboard,
    #[cfg(target_os = "linux")]
    wayland_seat: offer::WaylandSeat,
    #[cfg(target_os = "linux")]
    original: Option<offer::Offer>,
    #[cfg(target_os = "linux")]
    verified: Option<offer::Offer>,
}

impl ArboardClipboard {
    pub(crate) fn new() -> Result<Self, BackendError> {
        arboard::Clipboard::new()
            .map(|inner| Self {
                inner,
                #[cfg(target_os = "linux")]
                wayland_seat: offer::WaylandSeat::default(),
                #[cfg(target_os = "linux")]
                original: None,
                #[cfg(target_os = "linux")]
                verified: None,
            })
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
        #[cfg(target_os = "linux")]
        {
            self.original = offer::current(&mut self.wayland_seat)?;
            let Some(original) = &self.original else {
                return Ok(SnapshotOutcome::Empty);
            };
            if !original.capturable() {
                return Ok(SnapshotOutcome::Uncapturable);
            }
        }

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
            #[cfg(target_os = "linux")]
            (None, None) => Ok(SnapshotOutcome::Uncapturable),
            #[cfg(not(target_os = "linux"))]
            (None, None) => Ok(SnapshotOutcome::Empty),
        }
    }

    fn set_text(&mut self, text: &str) -> Result<Option<()>, BackendError> {
        // The user could have copied an image while we fetched the snapshot.
        #[cfg(target_os = "linux")]
        if offer::current(&mut self.wayland_seat)? != self.original {
            return Err(BackendError::Other(
                "clipboard changed during snapshot".into(),
            ));
        }
        self.inner.set_text(text).map(|()| None).map_err(map_error)
    }

    fn get_text(&mut self) -> Result<String, BackendError> {
        let text = self.inner.get_text().map_err(map_error)?;
        #[cfg(target_os = "linux")]
        {
            // The first read verifies the write. On the restore read even the
            // same text can be a new copy with an image or a new X11 owner.
            let now =
                offer::current(&mut self.wayland_seat)?.ok_or(BackendError::ContentNotAvailable)?;
            if !now.plain_text_only() || self.verified.as_ref().is_some_and(|prior| prior != &now) {
                return Err(BackendError::ContentNotAvailable);
            }
            self.verified = Some(now);
        }
        Ok(text)
    }

    fn current_token(&mut self) -> Option<()> {
        None
    }

    fn restore(&mut self, snapshot: &ArboardSnapshot) -> Result<(), BackendError> {
        #[cfg(target_os = "linux")]
        use arboard::SetExtLinux as _;

        let set = self.inner.set();
        #[cfg(target_os = "linux")]
        let set = set.exclude_from_history();
        match snapshot {
            ArboardSnapshot::FileList(files) => set.file_list(files),
            ArboardSnapshot::Html { html, alt } => set.html(html.as_str(), alt.as_deref()),
            ArboardSnapshot::Text(text) => set.text(text),
        }
        .map_err(map_error)
    }

    fn clear(&mut self) -> Result<(), BackendError> {
        self.inner.clear().map_err(map_error)
    }
}
