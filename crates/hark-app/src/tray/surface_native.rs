//! The tray surface on Windows and macOS: the `TrayIcon` and its menu items
//! live right here, on the main thread, and updates are direct calls.
//!
//! macOS is why this is the main thread and not some worker: AppKit requires
//! every UI object on it. Windows only requires that the creating thread pump
//! messages, which the eframe event loop does. The Linux surface cannot use
//! this shape at all -- see `surface_gtk.rs`.

use super::{apply_update, build_menu, MeetingItems, TrayUpdate, VoiceItems};
use crate::pipeline::PipelineStatus;
use crate::tray::icon;
use hark_config::VoiceName;
use tray_icon::{TrayIcon, TrayIconBuilder};

pub(super) struct Surface {
    /// Keeps the OS icon alive; dropping it removes the tray entry.
    tray: TrayIcon,
    voices: VoiceItems,
    meeting: Option<MeetingItems>,
}

impl Surface {
    pub(super) fn create(
        status: &PipelineStatus,
        chord: &str,
        voice: VoiceName,
    ) -> Result<Surface, String> {
        let (menu, voices, meeting) = build_menu(voice)?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon(icon::build(icon::state(status)))
            .with_tooltip(icon::tooltip(status, chord))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Surface {
            tray,
            voices,
            meeting,
        })
    }

    /// OS-level set failures are logged and retried on the next state change;
    /// the in-window footer stays the authoritative status surface either way.
    pub(super) fn apply(&mut self, update: TrayUpdate) {
        apply_update(&self.tray, &self.voices, self.meeting.as_ref(), update);
    }
}
