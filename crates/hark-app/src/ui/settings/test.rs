//! Test connection (spec §3.6): transcribe the bundled fixture clip through
//! the configured provider on a background thread, plus one tiny chat call
//! when a cleanup provider would run. Results render inline under the
//! button and persist until the next test (never a vanishing toast).
//!
//! Error strings come verbatim from hark-stt / hark-voice / hark-keychain:
//! they already name the cause (rejected key vs timeout vs unknown model)
//! and never carry key material. No transport-error classification happens
//! here (LL-G: reqwest multipart masks transport errors).

use crate::theme;
use egui::{RichText, Ui};
use hark_config::Settings;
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
    tested: Option<Settings>,
}

impl TestConnection {
    pub fn new() -> Self {
        TestConnection {
            state: State::Idle,
            tested: None,
        }
    }

    pub fn stt_passed(&self) -> bool {
        matches!(&self.state, State::Done(r) if r.stt.is_ok())
    }

    pub fn reset(&mut self) {
        self.state = State::Idle;
        self.tested = None;
    }

    pub fn passed_for(&self, draft: &Settings) -> bool {
        self.stt_passed()
            && self
                .tested
                .as_ref()
                .is_some_and(|s| s.provider == draft.provider)
    }

    pub fn poll(&mut self) {
        if let State::Running(rx) = &self.state {
            if let Ok(report) = rx.try_recv() {
                self.state = State::Done(report);
            }
        }
    }

    /// Rendering does not consume completion; SettingsPage polls from App::logic.
    pub fn show(&mut self, ui: &mut Ui, draft: &Settings) {
        let running = matches!(self.state, State::Running(_));
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!running, egui::Button::new("Test connection"))
                .clicked()
            {
                self.tested = Some(draft.clone());
                self.state = State::Running(spawn(draft.clone(), ui.ctx().clone()));
            }
            if running {
                ui.add(egui::Spinner::new().size(16.0));
                ui.label(RichText::new("Testing against the provider").small());
            }
        });

        if let State::Done(report) = &self.state {
            show_report(ui, report);
        }
    }
}

fn show_report(ui: &mut Ui, report: &TestReport) {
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

    #[test]
    fn setup_readiness_requires_the_tested_provider_configuration_and_current_key() {
        let mut settings = Settings::default();
        let mut connection = TestConnection::new();
        assert!(!connection.passed_for(&settings));
        connection.tested = Some(settings.clone());
        connection.state = State::Done(TestReport {
            provider: settings.provider.kind.label().into(),
            model: settings.provider.resolved_model(),
            stt: Ok(SttPass {
                text: "A test".into(),
                ms: 20,
            }),
            cleanup: None,
        });
        assert!(connection.passed_for(&settings));
        settings.provider.model = Some("different-model".into());
        assert!(!connection.passed_for(&settings));
        settings = Settings::default();
        connection.reset();
        assert!(
            !connection.passed_for(&settings),
            "replacing/removing a key invalidates success"
        );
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
