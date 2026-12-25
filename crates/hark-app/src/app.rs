//! The application root: owns the settings, the pipeline controller, the
//! storage handle, and the current page. `logic` drains pipeline events (it
//! also runs while the window is hidden whenever `request_repaint` fires);
//! `ui` renders the shell. All of this stays on the main thread; the
//! pipeline and storage workers never do.

use crate::meeting::{MeetingController, MeetingStatus};
use crate::meeting_prompt::{PromptWindow, Reply};
use crate::pipeline::{PipelineController, PipelineStatus};
use crate::ui::history::HistoryPage;
use crate::ui::home::HomePage;
use crate::ui::invocations::InvocationsPage;
use crate::ui::meetings::MeetingsPage;
use crate::ui::settings::SettingsPage;
use crate::ui::spellbook::SpellbookPage;
use crate::ui::stats::StatsPage;
use crate::ui::{pages, settings, shell};
use crate::update::Updater;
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
    /// Declared before `activations` on purpose (same reasoning as
    /// `pipeline`/`storage`): fields drop in order, so the listener thread is
    /// stopped and joined before the channel it sends on goes away.
    _activation_listener: Option<hark_single_instance::ActivationListener>,
    /// Activation requests from later launches (Start menu, shortcut, taskbar)
    /// that found this instance already running. The listener thread only
    /// sends and wakes the loop; showing the window happens here, on the main
    /// thread. `None` if the listener could not start, which costs activation
    /// and nothing else.
    activations: Option<Receiver<()>>,
    /// Where the window opens: restored on the first `logic` pass, tracked
    /// from the root viewport, persisted by `save`.
    window: window_state::Memory,
    /// Set when startup found something worth showing the window for
    /// (onboarding, a stopped pipeline); consumed by the first `logic` pass.
    show_at_startup: bool,
}

impl HarkApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        install_gpu_diagnostics(cc);

        let (settings, load_error) = load_settings();
        reconcile_autostart(settings.startup.launch_at_login);
        let (storage, storage_error) = open_storage(&cc.egui_ctx);
        let initial_last_text = if settings.history.capture {
            storage
                .as_ref()
                .and_then(|s| s.reader().entries(None, 1, 0).ok())
                .and_then(|mut rows| rows.pop())
                .map(|entry| entry.final_text)
        } else {
            None
        };
        let mut pipeline = PipelineController::with_last_text(
            storage.as_ref().map(|s| s.sender()),
            initial_last_text,
        );
        let mut meetings = MeetingController::new(
            storage.as_ref().map(|s| s.sender()),
            storage.as_ref().and_then(|s| s.audio_key().cloned()),
        );
        // A broken config file stops meetings as it stops dictation.
        if load_error.is_none() {
            meetings.start(&settings, &cc.egui_ctx);
        }
        match load_error {
            None => pipeline.start(&settings, &cc.egui_ctx),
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
                key_related: true,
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

        // Window-first onboarding: land on Home when
        // dictation is live, on Settings when it needs attention.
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
        let show_at_startup = !pipeline.is_running();
        // A hidden window is not guaranteed a natural first frame; one
        // explicit repaint makes `logic` run (creating the tray, placing and
        // showing the window) even if the window never shows.
        wake_ui(&cc.egui_ctx);

        // Opt-in (default on): one background check at startup surfaces a
        // banner if a newer release exists. Runs on a worker thread.
        let mut updater = Updater::new();
        if settings.updates.check_on_startup {
            updater.start_check(&cc.egui_ctx);
        }

        // Same shape as the tray and pipeline pumps: a thread that owns the
        // blocking wait, a channel into the UI, and one repaint per event so a
        // hidden, idle window actually wakes up to drain it.
        let (activations, listener) = start_activation_listener(&cc.egui_ctx);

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
            _activation_listener: listener,
            activations,
            window: window_state::Memory::load(cc.storage),
            show_at_startup,
        }
    }

    /// Create the tray on the first callback: by then the event loop runs
    /// and we are on the main thread (macOS hard requirement, invisible on
    /// a Windows-only dev loop; right by construction). One attempt only.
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
            if let Some(storage) = &self.storage {
                let mut protected = self.meetings.finishing().to_vec();
                if let MeetingStatus::Recording { id, .. } = self.meetings.status() {
                    protected.push(id.clone());
                }
                storage.send(storage::StorageCmd::Meeting(
                    storage::meetings::MeetingCmd::EnforceCap {
                        cap_bytes: self.settings.meeting.audio_cap_bytes(),
                        protected,
                    },
                ));
            }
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

    /// A second launch asked us to surface. Land on History: someone who
    /// re-opens a running dictation app wants to see what it captured, and it
    /// matches where a healthy startup already lands.
    fn handle_activations(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.activations else { return };
        // Drain fully: several impatient clicks collapse into one show, and
        // leaving any queued would re-show the window on later frames.
        if rx.try_iter().count() == 0 {
            return;
        }
        log::info!("activated by a second launch; showing the window");
        self.page = pages::Page::History;
        show_window(ctx);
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

    /// Keep the recording overlay viewport registered for as long as the
    /// pipeline is live — not just while the chord is held. The overlay is one
    /// window that is shown and hidden (see `crate::overlay`), and egui retires
    /// a deferred viewport at the end of the first parent pass that stops
    /// registering it, so registration has to outlast the dictation. Called
    /// from `logic`, which runs even while the main window is hidden, so the
    /// overlay works during normal tray-daemon operation.
    ///
    /// The overlay only exists while a meter does (i.e. the pipeline is live);
    /// a stopped pipeline drops the registration and the window with it, and a
    /// restart builds a fresh one.
    fn show_recording_overlay(&mut self, ctx: &egui::Context) {
        let (Some(meter), Some(recording), Some(feedback)) = (
            self.pipeline.level_meter(),
            self.pipeline.recording_flag(),
            self.pipeline.overlay_feedback(),
        ) else {
            return;
        };
        let monitor = ctx.input(|i| i.viewport().monitor_size);
        crate::overlay::register(ctx, meter, recording, feedback, monitor);

        // A hidden overlay sleeps, so the pill's first frame of a dictation has
        // to be asked for from here. Harmless once it is up: it then drives its
        // own ~30 fps repaints.
        if matches!(self.pipeline.status(), PipelineStatus::Recording) {
            ctx.request_repaint_of(crate::overlay::viewport_id());
        }
    }
}

/// Make GPU trouble name itself in the log.
///
/// Both of the paths this covers are silent by construction. wgpu reports a
/// *lost device* by returning early from its error path without logging
/// anything at all, so the only trace one leaves is egui-wgpu's `Dropped frame
/// with error: Validation` — a warning indistinguishable from the harmless
/// kind. And neither eframe nor egui-wgpu installs an error handler or recovers
/// from device loss, so for every *other* wgpu error the default handler runs:
/// a bare `panic!` whose message goes to a stderr a windowed release build does
/// not have. A crash with no cause in the log was the result.
///
/// So name the device loss, and downgrade the fatal-by-default handler to a
/// logged error: a resident dictation daemon that drops a frame is better than
/// one that vanishes mid-sentence. The cap matters because a lost device makes
/// every later frame fail too, and a line per frame at 60 fps would push the
/// first cause out through the log's own rotation.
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
) -> (
    Option<Receiver<()>>,
    Option<hark_single_instance::ActivationListener>,
) {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    match hark_single_instance::listen(move || {
        // Send first, then wake: the loop must find the event already queued
        // when it runs, or the repaint drains nothing and the request is lost
        // until something else happens to wake the app.
        if tx.send(()).is_ok() {
            wake_ui(&ctx);
        }
    }) {
        Ok(listener) => (Some(rx), Some(listener)),
        Err(e) => {
            log::warn!("activation listener not started ({e}); a second launch will exit quietly");
            (None, None)
        }
    }
}

/// Wake the UI from a worker thread. Every background thread that sends into
/// the UI must call this, never `Context::request_repaint()`.
///
/// `request_repaint()` is `request_repaint_of(viewport_id())`, and
/// `viewport_id()` is *whichever viewport is mid-pass right now* — meaningless
/// from another thread, and during a dictation actively wrong: the recording
/// pill is a second viewport repainting at ~60 fps, so the pipeline event that
/// ENDS a dictation asks for a repaint of the pill. eframe then discards it as
/// outdated (the pill's pass counter has already moved on), and the request is
/// gone. Nothing wakes the main window, and only a root pass drains pipeline
/// events, updates the tray, and unregisters the overlay — which is how a
/// finished dictation left the pill on screen and the tray red until a tray
/// click forced a pass. Only the root viewport runs `App::logic`, so the root
/// is what "wake the UI" means everywhere in this crate.
pub(crate) fn wake_ui(ctx: &egui::Context) {
    ctx.request_repaint_of(egui::ViewportId::ROOT);
}

fn show_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    window_behavior::set_shown(ctx, true);
}

/// Bring the OS launch-at-login entry in line with the setting. Best-effort:
/// a registry failure is logged (label only) and never blocks startup or a
/// Save. Uses the native platform integration in `hark-autostart`.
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

/// Open the encrypted history database and start the storage worker. Failure
/// (missing data dir, unavailable OS keychain, or wrong storage key) disables
/// history/stats for the session without silently falling back to plaintext
/// and never blocks dictation itself.
fn open_storage(ctx: &egui::Context) -> (Option<storage::StorageHandle>, Option<String>) {
    let Some(dir) = hark_config::default_data_dir() else {
        let detail = "No OS data directory found; history and stats are disabled.".to_string();
        log::warn!("{detail}");
        return (None, Some(detail));
    };
    let keys = match hark_keychain::resolve_or_create_storage_keys() {
        Ok(keys) => keys,
        Err(e) => {
            let detail = format!("Cannot initialize local storage encryption key: {e}");
            log::error!("{detail}");
            return (None, Some(detail));
        }
    };
    let path = dir.join("hark.db");
    match storage::spawn(&path, &keys, ctx.clone()) {
        Ok(handle) => {
            log::info!("history database (AES-256-GCM): {}", path.display());
            (Some(handle), None)
        }
        Err(e) => {
            let detail = format!("Cannot open the history database: {e}");
            log::error!("{detail}");
            (None, Some(detail))
        }
    }
}

impl eframe::App for HarkApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // `logic` runs for the root viewport only (the recording overlay paints
        // through its own callback), so this is the one place that sees the
        // main window's geometry and nothing else's.
        self.window.tick(ctx);
        self.window_behavior.apply(ctx, &self.settings.general);
        if std::mem::take(&mut self.show_at_startup) {
            show_window(ctx);
        }
        self.ensure_tray(ctx);
        self.pipeline.drain_events();
        self.meetings.drain_events();
        self.sync_meeting_settings(ctx);
        for _ in 0..self.pipeline.drain_meeting_toggles() {
            self.meetings.toggle();
        }
        self.show_meeting_prompt(ctx);
        self.views.settings.poll();
        self.updater.poll();
        self.handle_tray_actions(ctx);
        self.handle_activations(ctx);
        self.handle_close(ctx);
        self.show_recording_overlay(ctx);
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

// Clean shutdown is structural: when `run_native` returns (an explicit exit,
// or a window close configured to exit / while trayless), `HarkApp` drops
// field by field.
// `PipelineController` drops the `PipelineHandle` (hook, worker, capture
// stop in order; the event pump follows), then `StorageHandle` joins the
// storage worker so the last history write commits before the process
// exits. The tray pumps park on global channels and die with the process;
// dropping `Tray` removes the OS icon.
