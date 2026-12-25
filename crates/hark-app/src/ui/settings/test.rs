//! Test connection (spec §3.6): transcribe the bundled fixture clip through
//! the configured provider on a background thread, plus one tiny chat call
//! when a cleanup provider would run. Results render inline under the
//! button while the tested settings and keys still apply.
//!
//! Error strings come verbatim from hark-stt / hark-voice / hark-keychain:
//! they already name the cause (rejected key vs timeout vs unknown model)
//! and never carry key material. No transport-error classification happens
//! here (LL-G: reqwest multipart masks transport errors).

use crate::theme;
use egui::{RichText, Ui};
use hark_config::{Provider, ProviderKind, Settings};
use std::sync::mpsc::{self, Receiver};

pub struct SttPass {
    pub text: String,
    pub ms: u128,
}

pub struct CleanupPass {
    pub model: String,
    pub ms: u128,
}

pub struct TestReport {
    pub provider: String,
    pub model: String,
    pub stt: Result<SttPass, String>,
    /// `None` when no cleanup call would run for the draft settings.
    pub cleanup: Option<Result<CleanupPass, String>>,
}

enum State {
    Idle,
    Running(Receiver<TestReport>),
    Done(TestReport),
}

pub struct TestConnection {
    state: State,
    tested: Option<Provider>,
    tested_voice: Option<hark_config::Voice>,
}

impl TestConnection {
    pub fn new() -> Self {
        TestConnection {
            state: State::Idle,
            tested: None,
            tested_voice: None,
        }
    }

    pub fn stt_passed(&self) -> bool {
        matches!(&self.state, State::Done(r) if r.stt.is_ok())
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// A cleanup key can be the speech key itself, including in Primary
    /// where the speech card is hidden. Dropping the receiver also prevents
    /// a late result from reviving the previous key's report.
    pub(super) fn key_changed(&mut self, account: &str) {
        if self
            .tested
            .as_ref()
            .is_some_and(|p| super::keys::same_account(p.kind.label(), account))
        {
            self.reset();
        } else if self
            .tested_voice
            .as_ref()
            .is_some_and(|voice| super::cleanup::uses_account(voice, account))
        {
            self.tested_voice = None;
        }
    }

    pub fn passed_for(&self, draft: &Settings) -> bool {
        self.stt_passed() && self.matches_speech(&draft.provider)
    }

    fn matches_speech(&self, provider: &Provider) -> bool {
        self.tested.as_ref().is_some_and(|tested| {
            if tested.kind == ProviderKind::Gemini && provider.kind == ProviderKind::Gemini {
                // Gemini's HTTP URL affects inherited chat only.
                tested.model == provider.model && tested.live_mode == provider.live_mode
            } else {
                tested == provider
            }
        })
    }

    fn matches_cleanup(&self, draft: &Settings) -> bool {
        self.tested_voice.as_ref() == Some(&draft.voice)
            && self.tested.as_ref() == Some(&draft.provider)
    }

    pub fn poll(&mut self) {
        if let State::Running(rx) = &self.state {
            if let Ok(report) = rx.try_recv() {
                self.state = State::Done(report);
            }
        }
    }

    /// Rendering does not consume completion; SettingsPage polls from App::logic.
    pub fn show(&mut self, ui: &mut Ui, saved: &Settings, draft: &Settings) {
        if self.tested.is_some() && !self.matches_speech(&draft.provider) {
            self.reset();
        }
        let running = matches!(self.state, State::Running(_));
        let blocked = super::keys::probe_needs_save(saved, draft, draft.voice.default, true);
        ui.horizontal(|ui| {
            let button = ui.add_enabled(!running && !blocked, egui::Button::new("Test connection"));
            if blocked {
                button.on_disabled_hover_text("Save the address change before testing the key.");
            } else if button.clicked() {
                self.tested = Some(draft.provider.clone());
                self.tested_voice = Some(draft.voice.clone());
                self.state = State::Running(spawn(draft.clone(), ui.ctx().clone()));
            }
            if running {
                ui.add(egui::Spinner::new().size(16.0));
                ui.label(RichText::new("Testing against the provider").small());
            }
        });

        if let State::Done(report) = &self.state {
            show_report(ui, report, self.matches_cleanup(draft));
        }
    }
}

fn show_report(ui: &mut Ui, report: &TestReport, cleanup_current: bool) {
    match &report.stt {
        Ok(pass) => {
            ui.horizontal(|ui| {
                ui.label(theme::icon_text(theme::icons::CHECK).color(theme::success(ui.visuals())));
                ui.add(
                    egui::Label::new(RichText::new(format!("\u{201C}{}\u{201D}", pass.text)))
                        .truncate(),
                );
            });
            ui.label(
                RichText::new(format!(
                    "{} ms · {} · {}",
                    pass.ms, report.provider, report.model
                ))
                .monospace()
                .weak(),
            );
        }
        Err(detail) => super::form::error_row(ui, detail),
    }
    if !cleanup_current {
        return;
    }
    match &report.cleanup {
        Some(Ok(pass)) => {
            ui.horizontal(|ui| {
                ui.label(theme::icon_text(theme::icons::CHECK).color(theme::success(ui.visuals())));
                ui.label(format!("Cleanup {}", pass.model));
                ui.label(RichText::new(format!("{} ms", pass.ms)).monospace().weak());
            });
        }
        Some(Err(detail)) => super::form::error_row(ui, &format!("Cleanup: {detail}")),
        None => {}
    }
}

/// Run the test on a named background thread; the UI never blocks a frame.
fn spawn(settings: Settings, ctx: egui::Context) -> Receiver<TestReport> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("hark-test-connection".to_string())
        .spawn(move || {
            let report = execute(&settings);
            let _ = tx.send(report);
            crate::app::wake_ui(&ctx);
        })
        .expect("spawning the test-connection thread cannot fail");
    rx
}

fn execute(settings: &Settings) -> TestReport {
    let provider = settings.provider.kind.label().to_string();
    // The model the test really ran: with Live transcribe on that is the
    // realtime one (a replay over its socket, so the live path is what gets
    // verified), not the batch pin `resolved_model` would name.
    let model = hark_pipeline::stt_route(&settings.provider).1;

    let key = hark_keychain::resolve_key(&provider);
    let stt = key
        .as_deref()
        .map_err(|e| e.to_string())
        .and_then(|k| stt_test(settings, k.to_owned()));
    let cleanup = cleanup_test(settings, key.as_deref(), settings.voice.default);

    TestReport {
        provider,
        model,
        stt,
        cleanup,
    }
}

/// The exact path the pipeline runs: same config mapping, same adapter.
fn stt_test(settings: &Settings, api_key: String) -> Result<SttPass, String> {
    let config = hark_pipeline::provider_config(settings, api_key).map_err(|e| e.to_string())?;
    let client = hark_stt::shared_client().map_err(|e| e.to_string())?;
    let adapter = hark_stt::build(&config, client).map_err(|e| e.to_string())?;
    let transcript = adapter
        .transcribe(hark_stt::fixture::SPIKE_WAV)
        .map_err(|e| e.to_string())?;
    Ok(SttPass {
        text: transcript.text,
        ms: transcript.request_ms,
    })
}

/// One tiny chat call when (and only when) `voice` would run cleanup.
/// Unlike the pipeline's fail-open build, a test failure is reported, not
/// silently degraded to verbatim.
///
/// `voice` is a parameter rather than `settings.voice.default` so the
/// cleanup section's own test button can probe a configured endpoint even
/// while the saved default voice is Verbatim (which runs no cleanup at all).
pub(super) fn cleanup_test(
    settings: &Settings,
    stt_key: Result<&str, &hark_keychain::KeyError>,
    voice: hark_config::VoiceName,
) -> Option<Result<CleanupPass, String>> {
    use hark_config::{CleanupKeySource, CleanupResolution};

    let resolved =
        match hark_config::resolve_cleanup_provider(&settings.provider, &settings.voice, voice) {
            CleanupResolution::Resolved(r) => r,
            CleanupResolution::Verbatim | CleanupResolution::VerbatimWithWarning { .. } => {
                return None
            }
        };

    let run = || -> Result<CleanupPass, String> {
        let api_key = match &resolved.key_source {
            CleanupKeySource::ReuseSttKey => stt_key.map_err(|e| e.to_string())?.to_owned(),
            CleanupKeySource::Account(account) => {
                hark_keychain::resolve_key_for(hark_keychain::CLEANUP_ENV_OVERRIDE, account)
                    .map_err(|e| e.to_string())?
            }
        };
        let config = hark_pipeline::cleanup_config(settings, &resolved, voice, api_key);
        let client = hark_stt::shared_client().map_err(|e| e.to_string())?;
        use hark_voice::CleanupProvider as _;
        let chat = hark_voice::openai_compatible::OpenAiCompatibleChat::new(&config, client)
            .map_err(|e| e.to_string())?;
        let cleaned = chat
            .clean("hold the key speak and release")
            .map_err(|e| e.to_string())?;
        Ok(CleanupPass {
            model: resolved.model.clone(),
            ms: cleaned.request_ms,
        })
    };
    Some(run())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pass(settings: &Settings) -> TestReport {
        TestReport {
            provider: settings.provider.kind.label().into(),
            model: settings.provider.resolved_model(),
            stt: Ok(SttPass {
                text: "A test".into(),
                ms: 20,
            }),
            cleanup: None,
        }
    }

    #[test]
    fn primary_shared_key_edit_invalidates_success_and_drops_in_flight_results() {
        let mut settings = Settings::from_toml("[provider]\nkind='openai'").unwrap();
        let mut connection = TestConnection::new();
        assert!(!connection.passed_for(&settings));
        connection.tested = Some(settings.provider.clone());
        connection.state = State::Done(pass(&settings));
        assert!(connection.passed_for(&settings));
        settings.local_stt.mode = hark_config::LocalMode::Primary;
        assert!(connection.passed_for(&settings));
        connection.key_changed("openai");
        settings.local_stt.mode = hark_config::LocalMode::Fallback;
        assert!(matches!(connection.state, State::Idle));
        assert!(!connection.passed_for(&settings));

        let (tx, rx) = mpsc::channel();
        connection.tested = Some(settings.provider.clone());
        connection.state = State::Running(rx);
        connection.key_changed("openai");
        assert!(tx.send(pass(&settings)).is_err());
    }

    #[test]
    fn gemini_chat_edits_keep_the_speech_pass_but_model_edits_do_not() {
        let mut settings = Settings::from_toml("[provider]\nkind='gemini'").unwrap();
        let mut connection = TestConnection {
            tested: Some(settings.provider.clone()),
            tested_voice: Some(settings.voice.clone()),
            state: State::Done(pass(&settings)),
        };
        assert!(connection.matches_cleanup(&settings));
        settings.provider.base_url = Some("https://chat.example/v1".into());
        assert!(connection.passed_for(&settings));
        assert!(!connection.matches_cleanup(&settings));
        settings.provider.model = Some("different-model".into());
        assert!(!connection.passed_for(&settings));
        let mut frame = egui::Context::default().run_ui(Default::default(), |ui| {
            connection.show(ui, &settings, &settings)
        });
        frame.textures_delta.clear();
        assert!(matches!(connection.state, State::Idle));
    }

    #[test]
    fn a_separate_cleanup_key_edit_invalidates_only_its_own_result() {
        let settings = Settings::from_toml(
            "[provider]\nkind='openai'\n[voice.provider]\nkind='openai'\nkey_account='secondary'",
        )
        .unwrap();
        let mut connection = TestConnection {
            tested: Some(settings.provider.clone()),
            tested_voice: Some(settings.voice.clone()),
            state: State::Done(pass(&settings)),
        };
        connection.key_changed("other");
        assert!(connection.matches_cleanup(&settings));
        connection.key_changed("secondary");
        assert!(!connection.matches_cleanup(&settings));
        assert!(connection.passed_for(&settings));
    }

    #[test]
    fn cleanup_reusing_the_speech_key_reports_the_keychain_failure() {
        let mut settings = Settings::default();
        settings.provider.kind = hark_config::ProviderKind::Openai;
        let error = hark_keychain::KeyError::Backend {
            account: "openai".into(),
            detail: "locked".into(),
        };
        let result = cleanup_test(&settings, Err(&error), hark_config::VoiceName::Clean);
        assert_eq!(result.unwrap().err(), Some(error.to_string()));
    }

    #[test]
    fn verbatim_voice_runs_no_cleanup_test() {
        let settings =
            Settings::from_toml("[provider]\nkind = \"openai\"\n[voice]\ndefault = \"verbatim\"")
                .unwrap();
        assert!(cleanup_test(&settings, Ok("k"), settings.voice.default).is_none());
    }

    #[test]
    fn deepgram_without_override_runs_no_cleanup_test() {
        // Deepgram has no chat product; resolution degrades with a warning
        // and the test section stays honest by showing nothing.
        let settings = Settings::default();
        assert!(cleanup_test(&settings, Ok("k"), settings.voice.default).is_none());
    }
}
