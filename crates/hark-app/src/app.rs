//! The application root: owns the settings, the pipeline controller, the
//! storage handle, and the current page. `logic` drains pipeline events (it
//! also runs while the window is hidden whenever `request_repaint` fires);
//! `ui` renders the shell. All of this stays on the main thread; the
//! pipeline and storage workers never do.

use crate::meeting::{MeetingController, MeetingStatus};
use crate::meeting_prompt::{PromptWindow, Reply};
use crate::pipeline::{KeyIssue, PipelineController, PipelineStatus};
use crate::ui::history::HistoryPage;
use crate::ui::home::HomePage;
use crate::ui::invocations::InvocationsPage;
use crate::ui::meetings::MeetingsPage;
use crate::ui::settings::SettingsPage;
use crate::ui::spellbook::SpellbookPage;
use crate::ui::stats::StatsPage;
use crate::ui::{pages, settings, shell};
use crate::update::{Handoff, Phase, Updater};
use crate::{storage, theme, tray, window_behavior, window_state};
use hark_config::{Settings, VoiceName};
use std::sync::mpsc::{self, Receiver};

pub struct HarkApp {
    /// The persisted model; only a settings Save (or spellbook edit)
    /// changes it. The in-progress form draft lives in `views.settings`.
    settings: Settings,
    /// Declared before `storage` on purpose: fields drop in order, so the
    /// pipeline (and its event pump, which holds a storage sender) is gone
    /// before `StorageHandle::drop` joins the worker to flush final writes.
    /// Both waits are bounded: a worker stuck in a stalled request is left
    /// behind rather than holding the quit open (and the pump with it).
    pipeline: PipelineController,
    /// Also before `storage`, for the same reason: dropping it closes a
    /// meeting in progress, and its pump's final writes (the meeting's end)
    /// must reach the storage worker before that worker is joined.
    meetings: MeetingController,
    /// The settings meeting mode last received; a Save that changed anything
    /// is applied live (never by restarting a meeting in progress).
    meetings_applied: Settings,
    meeting_prompt: PromptWindow,
    storage: Option<storage::StorageHandle>,
    /// Why storage is off, surfaced by the history/stats error states.
    storage_error: Option<String>,
    /// Created lazily on the first `logic` call (event loop running, main
    /// thread: the macOS requirement). `None` before that, and also after
    /// a failed attempt (`tray_failed` stops retries).
    tray: Option<tray::Tray>,
    tray_failed: bool,
    window_behavior: window_behavior::Behavior,
    page: pages::Page,
    views: pages::Views,
    /// Update check/self-update state, shared by the startup banner and the
    /// Settings section.
    updater: Updater,
    /// Taken once a verified restart has been handed to main. Ignore further
    /// input while the root close command passes through the event loop.
    handoff: Option<mpsc::Sender<Handoff>>,
    /// Declared before `activations` on purpose (same reasoning as
    /// `pipeline`/`storage`): fields drop in order, so the listener thread is
    /// stopped and joined before the channel it sends on goes away.
    _activation_listener: Option<hark_single_instance::ActivationListener>,
    #[cfg(target_os = "macos")]
    _reopen: crate::macos::Reopen,
    /// Activation requests from later launches (Start menu, shortcut, taskbar)
    /// that found this instance already running. The listener thread only
    /// sends and wakes the loop; showing the window happens here, on the main
    /// thread. LaunchServices can reopen a Mac app without a second process.
    activations: Receiver<()>,
    /// Where the window opens: restored on the first `logic` pass, tracked
    /// from the root viewport, persisted by `save`.
    window: window_state::Memory,
    /// Set when startup found something worth showing the window for
    /// (onboarding, a stopped pipeline); consumed by the first `logic` pass.
    show_at_startup: bool,
}

impl HarkApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        handoff: mpsc::Sender<Handoff>,
        update_failed: bool,
    ) -> Self {
        theme::apply(&cc.egui_ctx);
        install_gpu_diagnostics(cc);
        #[cfg(target_os = "linux")]
        crate::overlay::init_display(cc);

        let (settings, load_error) = load_settings();
        let (storage, storage_error) = storage::access::open(&cc.egui_ctx);
        let initial_last_text = newest_text(&settings, storage.as_ref());
        let mut pipeline = PipelineController::with_last_text(
            storage.as_ref().map(|s| s.sender()),
            initial_last_text,
        );
        let mut meetings = MeetingController::new(
            storage.as_ref().map(|s| s.sender()),
            storage.as_ref().and_then(|s| s.audio_key().cloned()),
        );
        match load_error {
            None => {
                reconcile_autostart(settings.startup.launch_at_login);
                meetings.apply_settings(&settings, &cc.egui_ctx);
                pipeline.start(&settings, &cc.egui_ctx);
            }
            // A broken config file must be visible, not silently defaulted
            // over: the app opens with the pipeline stopped and the cause
            // in the footer.
            Some(detail) => pipeline.mark_stopped(detail),
        }

        // No STT key at startup = guided onboarding (spec §3.11): the
        // Get Started card latches active on the settings page.
        let onboarding = matches!(
            pipeline.status(),
            PipelineStatus::Stopped {
                key_issue: Some(KeyIssue::Missing),
                ..
            }
        );
        let views = pages::Views {
            home: HomePage::new(),
            settings: SettingsPage::new(&settings, onboarding),
            spellbook: SpellbookPage::new(),
            invocations: InvocationsPage::new(),
            history: HistoryPage::new(),
            stats: StatsPage::new(),
            meetings: MeetingsPage::new(),
        };

        let page = if pipeline.is_running() {
            pages::Page::Home
        } else {
            pages::Page::Settings
        };

        // The window starts hidden (main.rs) and shows only when it has
        // something to say: onboarding or a stopped pipeline. A running
        // pipeline keeps the app in the tray, the daemon shape it is meant
        // to have. Showing waits for the first `logic` pass so the restored
        // geometry is applied first — viewport commands run in the order they
        // were queued, and made-visible-then-resized is a visible flash.
        let show_at_startup = !pipeline.is_running() || update_failed;
        // A hidden window is not guaranteed a natural first frame; one
        // explicit repaint makes `logic` run (creating the tray, placing and
        // showing the window) even if the window never shows.
        wake_ui(&cc.egui_ctx);

        // Opt-in (default on): one background check at startup surfaces a
        // banner if a newer release exists. Runs on a worker thread.
        let mut updater = Updater::new();
        if update_failed {
            updater.handoff_failed("Hark reopened without updating. Check that your recent changes were saved, then check for updates to try again.".into());
        } else if settings.updates.check_on_startup {
            updater.start_check(&cc.egui_ctx);
        }

        // Same shape as the tray and pipeline pumps: a thread that owns the
        // blocking wait, a channel into the UI, and one repaint per event so a
        // hidden, idle window actually wakes up to drain it.
        let (activate, activations) = mpsc::channel();
        #[cfg(target_os = "macos")]
        let reopen = crate::macos::Reopen::new(activate.clone(), cc.egui_ctx.clone());
        let listener = start_activation_listener(&cc.egui_ctx, activate);

        HarkApp {
            meetings_applied: settings.clone(),
            settings,
            pipeline,
            meetings,
            meeting_prompt: PromptWindow::new(),
            storage,
            storage_error,
            tray: None,
            tray_failed: false,
            window_behavior: window_behavior::Behavior::default(),
            page,
            views,
            updater,
            handoff: Some(handoff),
            _activation_listener: listener,
            #[cfg(target_os = "macos")]
            _reopen: reopen,
            activations,
            window: window_state::Memory::load(cc.storage),
            show_at_startup,
        }
    }

    /// Recheck immediately before accepting the prepared package. If work
    /// started during preparation, keep the download for an explicit retry.
    fn poll_update(&mut self, ctx: &egui::Context) -> bool {
        if matches!(
            self.updater.phase(),
            Phase::Installing(_) | Phase::Ready { .. } | Phase::Restarting(_)
        ) {
            self.updater.restart_blocker = if self.meetings.is_recording() {
                Some("Stop the meeting before restarting Hark.")
            } else if !self.meetings.finishing().is_empty() {
                Some("Wait for meeting processing to finish before restarting.")
            } else if let Some(reason) = self.views.meetings.restart_blocker() {
                Some(reason)
            } else if let Some(reason) = self
                .storage
                .as_mut()
                .and_then(storage::StorageHandle::restart_blocker)
            {
                Some(reason)
            } else if self.views.settings.draft != self.settings {
                Some("Save or discard Settings changes before restarting.")
            } else if self
                .views
                .invocations
                .has_unsaved_edits(&self.settings.invocations)
            {
                Some("Save or cancel your changes in Invocations before restarting.")
            } else if self
                .views
                .spellbook
                .has_unsaved_edits(&self.settings.spellbook.entries)
            {
                Some("Save or clear your changes in Spellbook before restarting.")
            } else {
                self.pipeline.restart_blocker()
            };
        }
        let Some(staged) = self.updater.poll(|| self.pipeline.try_retire_if_idle()) else {
            return false;
        };
        let drained = self
            .storage
            .as_mut()
            .and_then(storage::StorageHandle::take_drain_confirmation);
        let tx = self.handoff.take().expect("only one update handoff");
        if tx.send(Handoff { staged, drained }).is_err() {
            log::error!("update handoff receiver closed");
        }
        self.window_behavior.quit(ctx);
        true
    }

    /// Create the tray once on the first `logic` pass (see the `tray` field).
    fn ensure_tray(&mut self, ctx: &egui::Context) {
        if self.tray.is_some() || self.tray_failed {
            return;
        }
        match tray::Tray::create(
            ctx,
            self.pipeline.status(),
            &self.settings.hotkey.ptt_key,
            self.settings.voice.default,
        ) {
            Ok(tray) => self.tray = Some(tray),
            Err(e) => {
                self.tray_failed = true;
                log::error!("tray creation failed: {e}");
                // Without a tray there is no way back to a hidden window,
                // so show it; close falls through to quit (handle_close).
                show_window(ctx);
            }
        }
    }

    fn handle_tray_actions(&mut self, ctx: &egui::Context) {
        let actions = match &self.tray {
            Some(tray) => tray.take_actions(),
            None => return,
        };
        for action in actions {
            match action {
                tray::TrayAction::SelectVoice(voice) => self.select_voice(voice, ctx),
                tray::TrayAction::OpenSettings => {
                    self.page = pages::Page::Settings;
                    show_window(ctx);
                }
                tray::TrayAction::ShowWindow => show_window(ctx),
                // Never decided from the current status: the click may come
                // from a menu opened before the status changed (tray docs).
                tray::TrayAction::StartMeeting => self.meetings.start_manual(),
                tray::TrayAction::StopMeeting => self.meetings.stop(),
                tray::TrayAction::Quit => {
                    self.window_behavior.quit(ctx);
                }
            }
        }
    }

    /// A tray voice pick behaves like a spellbook edit: persist
    /// immediately, restart the pipeline (voices bake in at start), and
    /// mirror the settings draft so a later Save does not resurrect the
    /// old voice.
    fn select_voice(&mut self, voice: VoiceName, ctx: &egui::Context) {
        self.settings.voice.default = voice;
        self.views.settings.draft.voice.default = voice;
        if let Err(e) = settings::save_to_disk(&self.settings) {
            log::error!("tray voice change not persisted: {e}");
            self.views.settings.set_save_notice(Err(format!(
                "Voice changed for this session, but saving failed: {e}"
            )));
        }
        self.pipeline.start(&self.settings, ctx);
        if let Some(tray) = &mut self.tray {
            // Unconditional: native check items toggle themselves, so even
            // re-clicking the current voice needs its checkmark restored.
            tray.set_voice(voice);
        }
    }

    /// Apply a Save (or any other settings change) to meeting mode, and let
    /// a lowered storage cap take effect now rather than at the next meeting.
    /// Cheap when nothing changed: one comparison per `logic` pass.
    fn sync_meeting_settings(&mut self, ctx: &egui::Context) {
        if self.settings == self.meetings_applied {
            return;
        }
        let cap_changed =
            self.settings.meeting.audio_cap_mb != self.meetings_applied.meeting.audio_cap_mb;
        self.meetings.apply_settings(&self.settings, ctx);
        if cap_changed {
            self.meetings.enforce_cap();
        }
        self.meetings_applied = self.settings.clone();
    }

    /// Keep the detection prompt's viewport registered while meeting mode
    /// runs (like the recording overlay, from `logic`, so it works while the
    /// window is hidden) and act on the answer.
    fn show_meeting_prompt(&mut self, ctx: &egui::Context) {
        if !self.meetings.is_available() {
            return;
        }
        let prompt = self.meetings.prompt().map(|p| (p.name.clone(), p.shown));
        let reply = self.meeting_prompt.show(
            ctx,
            prompt.as_ref().map(|(name, shown)| (name.as_str(), *shown)),
        );
        match reply {
            Some(Reply::Answer(answer)) => self.meetings.answer(answer),
            Some(Reply::OpenSettings) => {
                self.meetings.answer(crate::meeting::Answer::Dismissed);
                self.page = pages::Page::Settings;
                self.views.settings.open(settings::Section::Meetings);
                show_window(ctx);
            }
            None => {}
        }
    }

    /// What the tray's meeting entry says.
    fn meeting_tray(&self) -> tray::MeetingTray {
        match self.meetings.status() {
            MeetingStatus::Unavailable(_) => tray::MeetingTray::Unavailable,
            MeetingStatus::Idle => tray::MeetingTray::Idle,
            MeetingStatus::Recording { started_ms, .. } => {
                let tz = jiff::tz::TimeZone::system();
                tray::MeetingTray::Recording {
                    since: crate::ui::meetings::local_clock(*started_ms, &tz),
                    stops_at: self
                        .meetings
                        .auto_stop()
                        .map(|(at, _)| crate::ui::meetings::local_clock_seconds(at, &tz)),
                }
            }
        }
    }

    /// Open storage again after the user restored its key, and hand it to the
    /// parts that started without it. Meetings never launched without storage,
    /// so replacing its controller cannot cut a recording.
    fn unlock_storage(&mut self, ctx: &egui::Context) {
        if self.storage.is_some() {
            return;
        }
        let (storage, error) = storage::access::open(ctx);
        self.views.settings.storage_unlocked(error.as_deref());
        self.storage_error = error;
        let Some(storage) = storage else { return };
        // The event pump takes its storage lane when a run starts.
        let running = self.pipeline.is_running();
        self.pipeline.stop();
        self.pipeline.attach_storage(
            storage.sender(),
            newest_text(&self.settings, Some(&storage)),
        );
        self.meetings =
            MeetingController::new(Some(storage.sender()), storage.audio_key().cloned());
        self.storage = Some(storage);
        self.meetings.apply_settings(&self.settings, ctx);
        if running {
            self.pipeline.start(&self.settings, ctx);
        }
    }

    /// A close that hides the window also cancels shortcut capture.
    fn handle_close(&mut self, ctx: &egui::Context) {
        if self
            .window_behavior
            .handle_close(ctx, &self.settings.general, self.tray.is_some())
        {
            self.views.settings.leave(&mut self.pipeline);
        }
    }

    /// Register the overlay on every `logic` pass while the pipeline is live,
    /// including when the window is hidden and between dictations (see
    /// [`crate::overlay::register`]). Stopping the pipeline drops the meter,
    /// ending registration and retiring the overlay window.
    fn show_recording_overlay(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let (Some(meter), Some(recording), Some(feedback)) = (
            self.pipeline.level_meter(),
            self.pipeline.recording_flag(),
            self.pipeline.overlay_feedback(),
        ) else {
            return;
        };
        let monitor = crate::overlay::root_monitor(frame);
        crate::overlay::register(ctx, meter, recording, feedback, monitor);

        // A hidden overlay sleeps, so the pill's first frame of a dictation has
        // to be asked for from here. Harmless once it is up: it then drives its
        // own ~30 fps repaints.
        if matches!(
            self.pipeline.status(),
            PipelineStatus::Recording | PipelineStatus::HandsFree
        ) {
            ctx.request_repaint_of(crate::overlay::viewport_id());
        }
    }
}

/// Make GPU trouble name itself in the log.
///
/// Without a device-lost callback, a dropped frame can be the only sign
/// of device loss. Other uncaptured wgpu errors panic by default. Log the
/// cause and let the app continue after a dropped frame.
///
/// A lost device can fail every subsequent frame. Cap repeated errors to
/// keep the first cause visible and limit log growth until startup rotation.
fn install_gpu_diagnostics(cc: &eframe::CreationContext<'_>) {
    let Some(render_state) = cc.wgpu_render_state.as_ref() else {
        log::warn!("no wgpu render state; GPU errors will go unreported");
        return;
    };

    render_state
        .device
        .set_device_lost_callback(|reason, message| {
            log::error!("wgpu device lost ({reason:?}): {message}");
        });

    const MAX_REPORTED: usize = 10;
    let reported = std::sync::atomic::AtomicUsize::new(0);
    render_state.device.on_uncaptured_error(std::sync::Arc::new(
        move |error: eframe::wgpu::Error| match reported
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        {
            n if n < MAX_REPORTED => log::error!("wgpu error: {error}"),
            n if n == MAX_REPORTED => {
                log::error!("wgpu error: further errors suppressed for this session");
            }
            _ => {}
        },
    ));
}

/// Start the activation listener, or log why not. Failure is not fatal: Hark
/// keeps running and only loses the ability to be re-opened from a shortcut,
/// so a hard error here would trade a minor annoyance for a dead app.
fn start_activation_listener(
    ctx: &egui::Context,
    tx: mpsc::Sender<()>,
) -> Option<hark_single_instance::ActivationListener> {
    let ctx = ctx.clone();
    match hark_single_instance::listen(move || {
        // Send first, then wake: the loop must find the event already queued
        // when it runs, or the repaint drains nothing and the request is lost
        // until something else happens to wake the app.
        if tx.send(()).is_ok() {
            wake_ui(&ctx);
        }
    }) {
        Ok(listener) => Some(listener),
        Err(e) => {
            log::warn!("activation listener not started ({e}); a second launch will exit quietly");
            None
        }
    }
}

/// Wake the UI from a worker thread. Every background thread that sends into
/// the UI must call this, never `Context::request_repaint()`.
///
/// `request_repaint()` targets `viewport_id()`, whichever viewport is
/// mid-pass. During dictation that can be the animating pill. By the time
/// eframe sees the request, the pill's pass counter may have advanced and
/// eframe can discard the request as outdated. Only a root pass runs
/// `App::logic` to drain pipeline events and update the tray, so a finished
/// dictation could leave the tray red.
pub(crate) fn wake_ui(ctx: &egui::Context) {
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

/// A second launch changes pages before the shell can observe navigation.
/// Release the shortcut recorder here just as we would on a sidebar click.
fn handle_activations(
    ctx: &egui::Context,
    rx: &Receiver<()>,
    page: &mut pages::Page,
    leave_settings: impl FnOnce(),
) {
    // Drain fully so several clicks collapse into one show.
    if rx.try_iter().count() == 0 {
        return;
    }
    log::info!("activated by a second launch; showing the window");
    if *page == pages::Page::Settings {
        leave_settings();
    }
    *page = pages::Page::History;
    show_window(ctx);
}

fn show_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    window_behavior::set_shown(ctx, true);
}

/// Bring the OS launch-at-login entry in line with the setting. A failure
/// is logged and never blocks startup or a save.
pub(crate) fn reconcile_autostart(enabled: bool) {
    if let Err(e) = hark_autostart::reconcile(enabled) {
        log::warn!("could not update launch-at-login (enabled={enabled}): {e}");
    }
}

/// Load settings from the OS config dir. A missing file is defaults (first
/// run); a missing config dir is defaults with a warning (headless CI); a
/// file that exists but fails to parse or validate is an error the UI must
/// surface.
fn load_settings() -> (Settings, Option<String>) {
    let Some(path) = hark_config::default_config_path() else {
        log::warn!("no OS config dir found; using default settings");
        return (Settings::default(), None);
    };
    match Settings::load_with_migrations(&path) {
        Ok((s, migrations)) => {
            log::info!("settings: {} (missing file = defaults)", path.display());
            crate::pipeline::carry_migrated_key(&s, &migrations);
            (s, None)
        }
        Err(e) => (
            Settings::default(),
            Some(format!("cannot load {}: {e}", path.display())),
        ),
    }
}

/// The newest stored dictation, so paste-last works right after launch.
fn newest_text(settings: &Settings, storage: Option<&storage::StorageHandle>) -> Option<String> {
    if !settings.history.capture {
        return None;
    }
    let mut rows = storage?.reader().entries(None, 1, 0).ok()?;
    rows.pop().map(|entry| entry.final_text)
}

impl eframe::App for HarkApp {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.handoff.is_none() {
            return;
        }
        // `logic` runs for the root viewport only (the recording overlay paints
        // through its own callback), so this is the one place that sees the
        // main window's geometry and nothing else's.
        self.window.tick(ctx, frame);
        self.window_behavior.apply(ctx, &self.settings.general);
        if std::mem::take(&mut self.show_at_startup) {
            show_window(ctx);
        }
        self.ensure_tray(ctx);
        self.pipeline.drain_events();
        self.pipeline.apply_pending_refresh(&self.settings, ctx);
        self.sync_meeting_settings(ctx);
        self.meetings.drain_events(&self.settings, ctx);
        self.views.meetings.poll_exports();
        if self.poll_update(ctx) {
            return;
        }
        for _ in 0..self.pipeline.drain_meeting_toggles() {
            self.meetings.toggle();
        }
        self.show_meeting_prompt(ctx);
        self.views.spellbook.tick_suggestions(
            ctx,
            &self.settings,
            self.storage.as_ref(),
            self.pipeline.status(),
        );
        self.views.settings.poll();
        if self.views.settings.take_unlock_request() {
            self.unlock_storage(ctx);
        }
        self.handle_tray_actions(ctx);
        handle_activations(ctx, &self.activations, &mut self.page, || {
            self.views.settings.leave(&mut self.pipeline);
        });
        self.handle_close(ctx);
        self.show_recording_overlay(ctx, frame);
        let meeting_tray = self.meeting_tray();
        if let Some(tray) = &mut self.tray {
            tray.apply(
                self.pipeline.status(),
                &self.settings.hotkey.ptt_key,
                self.settings.voice.default,
                &meeting_tray,
            );
        }
    }

    /// Called by eframe's auto-save and once more on a clean exit. It can fire
    /// during ANY viewport's frame, which is exactly why the geometry written
    /// here is the cached root one rather than whatever is painting.
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.window.save(storage);
    }

    // clear_color is transparent so the recording overlay's borderless
    // viewport shows only its pill, not an opaque window fill. The main
    // window is opaque and fully painted by its panels, so a transparent
    // clear is invisible there.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.handoff.is_none() {
            return;
        }
        shell::show(
            ui,
            &mut self.page,
            &mut self.settings,
            &mut self.pipeline,
            &mut self.meetings,
            &mut self.views,
            &mut self.updater,
            self.storage.as_ref(),
            self.storage_error.as_deref(),
        );
        self.window_behavior.apply(ui.ctx(), &self.settings.general);
        window_behavior::tick_clock(ui.ctx());
        if self.views.settings.take_close_request() {
            self.window_behavior.quit(ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{ViewportCommand, ViewportId};

    #[test]
    fn after_a_failed_deletion_an_empty_editor_can_retry_saving_without_new_edits() {
        fn retry(mut show: impl FnMut(&mut egui::Ui) -> bool) {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let mut draw = |events| {
                let mut save = false;
                let mut frame = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        save |= show(ui);
                    },
                );
                frame.textures_delta.clear();
                (save, frame.shapes)
            };
            let (save, shapes) = draw(vec![]);
            assert!(!save);
            let pos = shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Retry saving" => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect("save retry");
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            assert!(
                draw(vec![
                    egui::Event::PointerMoved(pos),
                    click(true),
                    click(false)
                ])
                .0
            );
        }
        let mut settings = Settings::default();
        settings.spellbook.entries.clear();
        settings.invocations.entries.clear();
        let mut book = SpellbookPage::new();
        let mut invocations = InvocationsPage::new();
        book.set_notice(Some("Save failed".into()));
        invocations.set_notice(Some("Save failed".into()));
        assert!(book.has_unsaved_edits(&settings.spellbook.entries));
        assert!(invocations.has_unsaved_edits(&settings.invocations));
        retry(|ui| book.show(ui, &mut settings.spellbook.entries));
        retry(|ui| invocations.show(ui, &mut settings.invocations));
        book.set_notice(None);
        invocations.set_notice(None);
        assert!(!book.has_unsaved_edits(&settings.spellbook.entries));
        assert!(!invocations.has_unsaved_edits(&settings.invocations));
    }

    #[test]
    fn second_launch_leaves_settings_and_restores_the_window_before_focus() {
        let ctx = egui::Context::default();
        ctx.options_mut(|options| options.sync_window_theme = false);
        let (tx, rx) = mpsc::channel();
        let mut page = pages::Page::Settings;
        let mut leaves = 0;
        handle_activations(&ctx, &rx, &mut page, || leaves += 1);
        assert!(page == pages::Page::Settings);
        assert_eq!(leaves, 0);

        tx.send(()).unwrap();
        tx.send(()).unwrap();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            handle_activations(ui.ctx(), &rx, &mut page, || leaves += 1);
        });
        output.textures_delta.clear();
        assert_eq!(leaves, 1);
        assert!(page == pages::Page::History);
        assert!(rx.try_recv().is_err());
        assert_eq!(
            output.viewport_output[&ViewportId::ROOT].commands,
            [
                ViewportCommand::Visible(true),
                ViewportCommand::Minimized(false),
                ViewportCommand::Focus,
            ]
        );
    }
}
