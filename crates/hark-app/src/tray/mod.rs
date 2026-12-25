//! System tray with voice selection, meeting controls, Open Hark, Settings
//! and Quit. The icon and tooltip reflect dictation and meeting state.
//! The first `App::logic` pass starts the tray on the main thread after
//! the event loop starts. Only macOS enforces this timing.
//!
//! **Where the OS objects live is the platform seam.** This module owns the
//! menu layout, the id-to-action mapping and the change detection — all pure,
//! all shared — and hands single [`TrayUpdate`]s to a `Surface`.
//! `surface_native` (Windows, macOS) holds the `TrayIcon` on the main thread
//! and calls straight through. `surface_gtk` (Linux) cannot: libappindicator
//! makes the tray out of GTK widgets, which need a GTK main loop that would
//! fight winit's for the main thread, so it runs them on a thread of their
//! own. Everything above the seam is identical on all three.
//!
//! Event delivery while the window is hidden: `MenuEvent::receiver()` and
//! `TrayIconEvent::receiver()` are global static channels, and a hidden,
//! idle window paints no frames to drain them. Same pattern as the
//! pipeline pump: one thread per receiver `recv()`s, forwards onto a
//! UI-side channel, and wakes the event loop per event. The global
//! channels never disconnect, so the pumps park in `recv` holding only a
//! `Context` clone and a sender, and die with the process.

pub mod icon;

#[cfg(target_os = "linux")]
#[path = "surface_gtk.rs"]
mod surface;
#[cfg(not(target_os = "linux"))]
#[path = "surface_native.rs"]
mod surface;

use crate::pipeline::PipelineStatus;
use crate::ui::settings::form::{voice_display, VOICES};
use hark_config::VoiceName;
use std::sync::mpsc::{self, Receiver};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconEvent};

const OPEN_SETTINGS_ID: &str = "open-settings";
const QUIT_ID: &str = "quit";
const VOICE_ID_PREFIX: &str = "voice:";
/// Start and stop meeting notes where native capture is supported.
///
/// **Two entries, never one toggle.** A Windows tray menu does not repaint
/// while it is open, so one entry whose label flips can be clicked under a
/// stale label: the call ended and auto-stop fired while the menu still said
/// "Stop meeting notes", and the click then *started* a new meeting nobody
/// asked for. With an id per intent, a stale "Stop" can only stop (a no-op
/// once nothing records), and a stale "Start" can only start.
const MEETING_START_ID: &str = "meeting-start";
const MEETING_STOP_ID: &str = "meeting-stop";
/// Open Hark on the current page on every platform. Linux's libappindicator
/// has no click events and macOS reports no double-click, so those platforms
/// need a menu item to bring Hark back without switching to Settings.
const SHOW_WINDOW_ID: &str = "show-window";

/// What a tray interaction asks of the app.
#[derive(Debug, PartialEq, Eq)]
pub enum TrayAction {
    SelectVoice(VoiceName),
    OpenSettings,
    /// Open Hark or double-click the Windows icon to restore the current page.
    ShowWindow,
    /// "Start meeting notes".
    StartMeeting,
    /// "Stop meeting notes".
    StopMeeting,
    Quit,
}

/// What the meeting menu entries say.
#[derive(Clone, PartialEq, Eq)]
pub enum MeetingTray {
    /// Turned off, or failed to start: the entries show but are disabled.
    Unavailable,
    Idle,
    /// Recording since this local time ("14:30"). A start time needs no
    /// ticking, so a hidden idle window never has to wake just to update it.
    Recording {
        since: String,
        /// Set once the detected app hung up: when the notes stop ("14:31:05").
        stops_at: Option<String>,
    },
}

const START_MEETING_LABEL: &str = "Start meeting notes";

impl MeetingTray {
    fn stop_label(&self) -> String {
        match self {
            MeetingTray::Unavailable | MeetingTray::Idle => "Stop meeting notes".to_string(),
            MeetingTray::Recording { since, .. } => format!("Stop meeting notes (since {since})"),
        }
    }

    fn update(&self) -> TrayUpdate {
        TrayUpdate::Meeting {
            start_enabled: *self == MeetingTray::Idle,
            stop_label: self.stop_label(),
            stop_enabled: matches!(self, MeetingTray::Recording { .. }),
        }
    }
}

/// One OS-level change to the tray. The diffing that produces these is pure
/// and lives in [`Tray::apply`]; a `Surface` only has to get them to the OS.
pub(crate) enum TrayUpdate {
    Icon(icon::TrayState),
    Tooltip(String),
    Voice(VoiceName),
    /// Which meeting entry is clickable, and the stop entry's text.
    Meeting {
        start_enabled: bool,
        stop_label: String,
        stop_enabled: bool,
    },
}

type VoiceItems = Vec<(VoiceName, CheckMenuItem)>;

/// The two meeting entries (see [`MEETING_START_ID`]).
pub(crate) struct MeetingItems {
    pub start: MenuItem,
    pub stop: MenuItem,
}

pub struct Tray {
    /// Owns the OS objects, wherever this platform requires them to live.
    /// Dropping it removes the tray entry.
    surface: surface::Surface,
    actions: Receiver<TrayAction>,
    shown: icon::TrayState,
    tooltip: String,
    checked: VoiceName,
    meeting: MeetingTray,
}

impl Tray {
    /// Create the tray at most once per process. A second set of pumps
    /// would split events from the global channels with the first.
    pub fn create(
        ctx: &egui::Context,
        status: &PipelineStatus,
        chord: &str,
        voice: VoiceName,
    ) -> Result<Tray, String> {
        let surface = surface::Surface::create(status, chord, voice)?;
        Ok(Tray {
            surface,
            actions: spawn_pumps(ctx.clone()),
            shown: icon::state(status),
            tooltip: icon::tooltip(status, chord),
            checked: voice,
            meeting: MeetingTray::Unavailable,
        })
    }

    /// Drain pending tray interactions; called from `App::logic`.
    pub fn take_actions(&self) -> Vec<TrayAction> {
        let mut out = Vec::new();
        while let Ok(action) = self.actions.try_recv() {
            out.push(action);
        }
        out
    }

    /// Reconcile the OS tray with the pipeline + settings; cheap no-op
    /// unless something changed. This runs every frame, so the diffing is the
    /// point: on Linux each update also costs a channel hop and a PNG
    /// rewritten to a temp file, which is not something to do 60 times a
    /// second for a state that did not change.
    pub fn apply(
        &mut self,
        status: &PipelineStatus,
        chord: &str,
        voice: VoiceName,
        meeting: &MeetingTray,
    ) {
        let (state, tooltip) = with_meeting(status, chord, meeting);
        if state != self.shown {
            self.surface.apply(TrayUpdate::Icon(state));
            self.shown = state;
        }
        if tooltip != self.tooltip {
            self.surface.apply(TrayUpdate::Tooltip(tooltip.clone()));
            self.tooltip = tooltip;
        }
        if voice != self.checked {
            self.set_voice(voice);
        }
        if *meeting != self.meeting {
            self.surface.apply(meeting.update());
            self.meeting = meeting.clone();
        }
    }

    /// Force every check item to the radio-group truth. Unconditional on
    /// purpose: a native `CheckMenuItem` toggles itself on click, so even a
    /// click on the already-selected voice needs its checkmark restored.
    pub fn set_voice(&mut self, voice: VoiceName) {
        self.surface.apply(TrayUpdate::Voice(voice));
        self.checked = voice;
    }
}

/// The icon and tooltip once a meeting is in the picture. The recording state
/// must be visible at all times while a meeting records (plan §4.7), so an
/// otherwise idle tray shows the recording disc; dictation's own states
/// (recording, processing, an error) still win while they last.
fn with_meeting(
    status: &PipelineStatus,
    chord: &str,
    meeting: &MeetingTray,
) -> (icon::TrayState, String) {
    let state = icon::state(status);
    match meeting {
        MeetingTray::Recording { since, stops_at } if state == icon::TrayState::Idle => (
            icon::TrayState::Recording,
            match stops_at {
                Some(at) => format!("Hark: the call ended; meeting notes stop at {at}"),
                None => format!("Hark: taking meeting notes since {since}"),
            },
        ),
        _ => (state, icon::tooltip(status, chord)),
    }
}

/// Build the menu and hand back the voice items, which stay live so their
/// checkmarks can be set later. Shared by both surfaces: the layout and the
/// ids are what [`action_for_id`] decodes, so they must not diverge by
/// platform.
/// Also hands back the meeting entries where meetings exist.
fn build_menu(voice: VoiceName) -> Result<(Menu, VoiceItems, Option<MeetingItems>), String> {
    let menu = Menu::new();
    menu.append(&MenuItem::new("Voice", false, None))
        .map_err(|e| e.to_string())?;
    let mut voices = Vec::new();
    for v in VOICES {
        let item = CheckMenuItem::with_id(
            format!("{VOICE_ID_PREFIX}{}", v.label()),
            voice_display(v),
            true,
            v == voice,
            None,
        );
        menu.append(&item).map_err(|e| e.to_string())?;
        voices.push((v, item));
    }
    menu.append(&PredefinedMenuItem::separator())
        .map_err(|e| e.to_string())?;
    let meeting = if hark_pipeline::meeting::meetings_supported() {
        let items = MeetingItems {
            start: MenuItem::with_id(MEETING_START_ID, START_MEETING_LABEL, false, None),
            stop: MenuItem::with_id(
                MEETING_STOP_ID,
                MeetingTray::Unavailable.stop_label(),
                false,
                None,
            ),
        };
        menu.append(&items.start).map_err(|e| e.to_string())?;
        menu.append(&items.stop).map_err(|e| e.to_string())?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|e| e.to_string())?;
        Some(items)
    } else {
        None
    };
    menu.append(&MenuItem::with_id(SHOW_WINDOW_ID, "Open Hark", true, None))
        .map_err(|e| e.to_string())?;
    menu.append(&MenuItem::with_id(
        OPEN_SETTINGS_ID,
        "Settings…",
        true,
        None,
    ))
    .map_err(|e| e.to_string())?;
    menu.append(&PredefinedMenuItem::separator())
        .map_err(|e| e.to_string())?;
    menu.append(&MenuItem::with_id(QUIT_ID, "Quit Hark", true, None))
        .map_err(|e| e.to_string())?;
    Ok((menu, voices, meeting))
}

/// Run on the thread that created the tray and its menu items.
fn apply_update(
    tray: &TrayIcon,
    voices: &[(VoiceName, CheckMenuItem)],
    meeting: Option<&MeetingItems>,
    update: TrayUpdate,
) {
    match update {
        TrayUpdate::Icon(state) => {
            if let Err(e) = tray.set_icon(Some(icon::build(state))) {
                log::warn!("tray icon update failed: {e}");
            }
        }
        TrayUpdate::Tooltip(tooltip) => {
            // libappindicator has no tooltips, so this is a no-op on Linux.
            if let Err(e) = tray.set_tooltip(Some(&tooltip)) {
                log::warn!("tray tooltip update failed: {e}");
            }
        }
        TrayUpdate::Voice(voice) => {
            for (v, item) in voices {
                item.set_checked(*v == voice);
            }
        }
        TrayUpdate::Meeting {
            start_enabled,
            stop_label,
            stop_enabled,
        } => {
            if let Some(items) = meeting {
                items.start.set_enabled(start_enabled);
                items.stop.set_text(stop_label);
                items.stop.set_enabled(stop_enabled);
            }
        }
    }
}

/// One pump thread per global receiver (module docs). Menu clicks arrive
/// as ids; icon double-clicks bring the window back.
fn spawn_pumps(ctx: egui::Context) -> Receiver<TrayAction> {
    let (tx, rx) = mpsc::channel();
    let menu_tx = tx.clone();
    let menu_ctx = ctx.clone();
    std::thread::Builder::new()
        .name("hark-tray-menu-pump".to_string())
        .spawn(move || {
            for event in MenuEvent::receiver() {
                let Some(action) = action_for_id(event.id.as_ref()) else {
                    continue;
                };
                if menu_tx.send(action).is_err() {
                    break;
                }
                crate::app::wake_ui(&menu_ctx);
            }
        })
        .expect("spawning the tray menu pump cannot fail");
    std::thread::Builder::new()
        .name("hark-tray-icon-pump".to_string())
        .spawn(move || {
            for event in TrayIconEvent::receiver() {
                if !matches!(event, TrayIconEvent::DoubleClick { .. }) {
                    continue;
                }
                if tx.send(TrayAction::ShowWindow).is_err() {
                    break;
                }
                crate::app::wake_ui(&ctx);
            }
        })
        .expect("spawning the tray icon pump cannot fail");
    rx
}

/// Menu id -> action (the testable seam). Unknown ids are ignored, not
/// errors: muda can synthesize events we never subscribed to.
fn action_for_id(id: &str) -> Option<TrayAction> {
    if id == OPEN_SETTINGS_ID {
        return Some(TrayAction::OpenSettings);
    }
    if id == SHOW_WINDOW_ID {
        return Some(TrayAction::ShowWindow);
    }
    if id == QUIT_ID {
        return Some(TrayAction::Quit);
    }
    if id == MEETING_START_ID {
        return Some(TrayAction::StartMeeting);
    }
    if id == MEETING_STOP_ID {
        return Some(TrayAction::StopMeeting);
    }
    let label = id.strip_prefix(VOICE_ID_PREFIX)?;
    VOICES
        .into_iter()
        .find(|v| v.label() == label)
        .map(TrayAction::SelectVoice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_voice_menu_id_round_trips_to_its_select_action() {
        for v in VOICES {
            let id = format!("{VOICE_ID_PREFIX}{}", v.label());
            assert_eq!(action_for_id(&id), Some(TrayAction::SelectVoice(v)));
        }
    }

    #[test]
    fn fixed_menu_ids_map_to_their_actions() {
        assert_eq!(
            action_for_id("open-settings"),
            Some(TrayAction::OpenSettings)
        );
        assert_eq!(action_for_id("quit"), Some(TrayAction::Quit));
        assert_eq!(action_for_id("show-window"), Some(TrayAction::ShowWindow));
        assert_eq!(
            action_for_id("meeting-start"),
            Some(TrayAction::StartMeeting)
        );
        assert_eq!(action_for_id("meeting-stop"), Some(TrayAction::StopMeeting));
    }

    #[test]
    fn a_recording_meeting_shows_on_an_idle_tray_but_dictation_wins() {
        let recording = MeetingTray::Recording {
            since: "14:30".to_string(),
            stops_at: None,
        };
        let (state, tooltip) = with_meeting(&PipelineStatus::Idle, "F9", &recording);
        assert_eq!(state, icon::TrayState::Recording);
        assert!(tooltip.contains("meeting notes since 14:30"));
        let (state, _) = with_meeting(&PipelineStatus::Processing, "F9", &recording);
        assert_eq!(state, icon::TrayState::Processing);
        let (state, _) = with_meeting(&PipelineStatus::Idle, "F9", &MeetingTray::Idle);
        assert_eq!(state, icon::TrayState::Idle);
    }

    #[test]
    fn a_hung_up_call_says_when_the_notes_stop() {
        let ending = MeetingTray::Recording {
            since: "14:30".to_string(),
            stops_at: Some("14:52:07".to_string()),
        };
        let (state, tooltip) = with_meeting(&PipelineStatus::Idle, "F9", &ending);
        assert_eq!(state, icon::TrayState::Recording);
        assert!(tooltip.contains("stop at 14:52:07"), "{tooltip}");
    }

    fn meeting_update(m: &MeetingTray) -> (bool, String, bool) {
        match m.update() {
            TrayUpdate::Meeting {
                start_enabled,
                stop_label,
                stop_enabled,
            } => (start_enabled, stop_label, stop_enabled),
            _ => unreachable!("MeetingTray::update builds a Meeting update"),
        }
    }

    #[test]
    fn the_stop_entry_names_its_start_time() {
        let recording = MeetingTray::Recording {
            since: "09:05".to_string(),
            stops_at: None,
        };
        assert_eq!(
            meeting_update(&recording),
            (false, "Stop meeting notes (since 09:05)".to_string(), true)
        );
    }

    #[test]
    fn exactly_one_meeting_entry_is_clickable_and_none_when_unavailable() {
        assert_eq!(
            meeting_update(&MeetingTray::Idle),
            (true, "Stop meeting notes".to_string(), false)
        );
        let (start, _, stop) = meeting_update(&MeetingTray::Unavailable);
        assert!(!start && !stop);
    }

    #[test]
    fn unknown_ids_are_ignored() {
        assert_eq!(action_for_id("voice:robotic"), None);
        assert_eq!(action_for_id("nonsense"), None);
        assert_eq!(action_for_id(""), None);
    }
}
