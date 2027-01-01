//! The cleanup-provider section (spec §3.6): inherited display by default,
//! explicit override expandable, and its own key section when the keychain
//! account differs from the STT provider's. In on-device Primary the Speech
//! to text key box is hidden, so a voice that reuses that key shows it here.

use crate::theme;
use crate::ui::settings::form::{none_if_empty, FormBufs};
use crate::ui::settings::keys::{same_account, KeyChange, KeySection};
use crate::ui::settings::test::{cleanup_test, CleanupPass};
use crate::ui::widgets::inline_error;
use egui::{CollapsingHeader, RichText, TextEdit, Ui};
use hark_config::{
    CleanupKeySource, CleanupResolution, LocalMode, ProviderKind, Settings, VoiceName,
    VoiceProvider,
};
use std::sync::mpsc::{self, Receiver};

pub(super) fn default_provider(kind: ProviderKind) -> VoiceProvider {
    VoiceProvider {
        kind,
        base_url: None,
        model: None,
        temperature: None,
        reasoning_effort: None,
        key_account: None,
    }
}

fn provider_picker(ui: &mut Ui, draft: &mut Settings, bufs: &mut FormBufs) -> bool {
    let current = draft.voice.provider.as_ref().map(|p| p.kind);
    let mut override_on = current.is_some();
    ui.checkbox(&mut override_on, "Use a different provider for cleanup");
    let selected = override_on.then(|| {
        let mut kind = current.unwrap_or(ProviderKind::Openai);
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut kind, ProviderKind::Openai, "OpenAI");
            // Gemini chat uses REST even in builds without Live speech.
            ui.radio_value(&mut kind, ProviderKind::Gemini, "Gemini");
            ui.radio_value(
                &mut kind,
                ProviderKind::OpenaiCompatible,
                "OpenAI-compatible",
            );
        });
        kind
    });
    if selected == current {
        return false;
    }

    // Reset the whole override, including hidden tuning, before this frame's
    // editors can pair the new account with the previous provider's gateway.
    draft.voice.provider = selected.map(default_provider);
    bufs.cleanup_model.clear();
    bufs.cleanup_base_url.clear();
    bufs.cleanup_key_account.clear();
    true
}

/// Returns the account changed here, including the shared STT key in Primary.
pub(super) fn section(
    ui: &mut Ui,
    saved: &Settings,
    draft: &mut Settings,
    bufs: &mut FormBufs,
    cleanup_keys: &mut Option<KeySection>,
    stt_keys: &mut KeySection,
    test: &mut CleanupTest,
) -> Option<KeyChange> {
    let primary = draft.local_stt.mode == LocalMode::Primary;
    let mut changed = None;
    CollapsingHeader::new("Cleanup provider")
        .default_open(false)
        .show(ui, |ui| {
            if provider_picker(ui, draft, bufs) {
                *cleanup_keys = None;
                if primary {
                    stt_keys.clear_editor();
                }
            }

            let stt_account = draft.provider.kind.label();
            if let Some(p) = &mut draft.voice.provider {
                ui.label(RichText::new("Chat model").weak());
                let hint = if p.kind == ProviderKind::OpenaiCompatible {
                    "Leave blank only if the server picks a model".to_owned()
                } else {
                    format!("{} (default)", default_provider(p.kind).resolved_model())
                };
                ui.add(TextEdit::singleline(&mut bufs.cleanup_model).hint_text(hint));
                p.model = none_if_empty(&bufs.cleanup_model);

                ui.label(RichText::new("Base URL").weak());
                ui.add(TextEdit::singleline(&mut bufs.cleanup_base_url).hint_text(
                    if p.kind == ProviderKind::OpenaiCompatible {
                        "https://host/v1 (required)"
                    } else {
                        "provider default"
                    },
                ));
                p.base_url = none_if_empty(&bufs.cleanup_base_url);
                if p.kind == ProviderKind::OpenaiCompatible && p.base_url.is_none() {
                    inline_error(ui, "OpenAI-compatible endpoints need a base URL.");
                } else if p.missing_required_model() {
                    inline_error(
                        ui,
                        "This endpoint requires a chat model. Enter its model ID above.",
                    );
                }

                ui.label(RichText::new("Keychain account").weak());
                ui.add(
                    TextEdit::singleline(&mut bufs.cleanup_key_account)
                        .hint_text(format!("{} (default)", p.kind.label())),
                );
                p.key_account = none_if_empty(&bufs.cleanup_key_account);

                let account = p
                    .key_account
                    .clone()
                    .unwrap_or_else(|| p.kind.label().to_string());
                if same_account(&account, stt_account) && primary {
                    // The same section as the hidden Speech to text box, so
                    // its cached status (and the no-key callout) stays true.
                    changed = stt_keys.show(ui, saved, draft);
                    *cleanup_keys = None;
                } else if same_account(&account, stt_account) {
                    let text = match stt_keys.status() {
                        hark_keychain::KeyStatus::Stored => {
                            format!("Uses the \"{account}\" key stored for speech to text.")
                        }
                        hark_keychain::KeyStatus::Missing => {
                            format!("No key stored for \"{account}\". Add it under Speech to text.")
                        }
                        hark_keychain::KeyStatus::Backend(_) => {
                            format!("Can't check the shared \"{account}\" key. See Speech to text.")
                        }
                    };
                    ui.label(RichText::new(text).small().weak());
                    *cleanup_keys = None;
                } else {
                    let section =
                        cleanup_keys.get_or_insert_with(|| KeySection::new("cleanup", &account));
                    section.sync_account(&account);
                    changed = section.show(ui, saved, draft);
                }
            } else {
                *cleanup_keys = None;
                inherited_line(ui, draft);
                if draft.provider.kind == ProviderKind::Gemini {
                    // Gemini Live uses a fixed socket. Only inherited chat requests
                    // use this override, including notes with a Verbatim voice.
                    let default = default_provider(ProviderKind::Gemini)
                        .resolved_base_url()
                        .expect("Gemini has a default chat URL");
                    ui.label(
                        RichText::new("Gemini chat base URL for cleanup and meeting notes").weak(),
                    );
                    ui.add(
                        TextEdit::singleline(&mut bufs.base_url)
                            .desired_width(f32::INFINITY)
                            .hint_text(default),
                    );
                    draft.provider.base_url = none_if_empty(&bufs.base_url);
                }
                if primary && reuses_stt_key(draft) {
                    changed = stt_keys.show(ui, saved, draft);
                }
            }

            ui.add_space(6.0);
            test.show(ui, saved, draft);
        });
    changed
}

fn reuses_stt_key(draft: &Settings) -> bool {
    matches!(
        hark_config::resolve_cleanup_provider(
            &draft.provider,
            &draft.voice,
            draft.voice.cleanup_voice()
        ),
        CleanupResolution::Resolved(r) if r.key_source == CleanupKeySource::ReuseSttKey
    )
}

/// Where text that is not a dictation goes (`hark_pipeline::text_provider`),
/// by name. `None` when nothing usable is configured.
pub(super) fn text_provider_name(draft: &Settings) -> Option<&'static str> {
    match hark_config::resolve_cleanup_provider(&draft.provider, &draft.voice, VoiceName::Notes) {
        CleanupResolution::Resolved(p) => {
            crate::theme::provider_chip(p.kind.label()).map(|(_, name)| name)
        }
        _ => None,
    }
}

/// Inherited cleanup is covered by the speech account check.
pub(super) fn uses_account(voice: &hark_config::Voice, account: &str) -> bool {
    voice.cleanup_voice() != VoiceName::Verbatim && names_account(voice, account)
}

/// Is `account` the cleanup provider's own, whether or not any voice uses it?
pub(super) fn names_account(voice: &hark_config::Voice, account: &str) -> bool {
    voice.provider.as_ref().is_some_and(|p| {
        same_account(
            p.key_account.as_deref().unwrap_or_else(|| p.kind.label()),
            account,
        )
    })
}

/// The cleanup section's own test button: one tiny chat call against
/// whatever this section is currently configured to use.
///
/// Separate from the provider-level "Test connection" (which only probes
/// cleanup when the *default voice* would run one). A user with an explicit
/// endpoint and a Verbatim default has no other way to find out whether the
/// key, base URL, and model actually work.
pub struct CleanupTest {
    state: State,
    tested: Option<(VoiceName, CleanupResolution)>,
}

enum State {
    Idle,
    Running(Receiver<Outcome>),
    Done(Outcome),
}

struct Outcome {
    /// The voice the probe ran under; worth naming when it is not the
    /// user's default (see `probe_voice`).
    voice: VoiceName,
    result: Result<CleanupPass, String>,
}

impl CleanupTest {
    pub fn new() -> Self {
        CleanupTest {
            state: State::Idle,
            tested: None,
        }
    }

    pub(super) fn key_changed(&mut self, changed: &str) {
        if let Some((_, CleanupResolution::Resolved(provider))) = &self.tested {
            let account = match &provider.key_source {
                CleanupKeySource::ReuseSttKey => provider.kind.label(),
                CleanupKeySource::Account(account) => account.as_str(),
            };
            if same_account(account, changed) {
                *self = Self::new();
            }
        }
    }

    pub fn poll(&mut self) {
        if let State::Running(rx) = &self.state {
            if let Ok(outcome) = rx.try_recv() {
                self.state = State::Done(outcome);
            }
        }
    }

    fn show(&mut self, ui: &mut Ui, saved: &Settings, draft: &Settings) {
        // Resolution is pure and cheap, so the button can say up front why
        // it would do nothing instead of running and reporting silence.
        let voice = probe_voice(draft);
        let target = (
            voice,
            hark_config::resolve_cleanup_provider(&draft.provider, &draft.voice, voice),
        );
        let resolvable = matches!(target.1, CleanupResolution::Resolved(_));
        if self.tested.as_ref().is_some_and(|tested| tested != &target) {
            *self = Self::new();
        }

        let running = matches!(self.state, State::Running(_));
        let blocked = super::keys::probe_needs_save(saved, draft, voice, false);
        ui.horizontal(|ui| {
            let enabled = resolvable && !running && !blocked;
            let button = ui.add_enabled(enabled, egui::Button::new("Test cleanup"));
            if enabled && button.clicked() {
                self.tested = Some(target);
                self.state = State::Running(spawn(draft.clone(), voice, ui.ctx().clone()));
            }
            if blocked {
                button.on_disabled_hover_text("Save the address change before testing the key.");
            } else if !resolvable {
                button.on_disabled_hover_text("No cleanup provider resolves from these settings.");
            }
            if running {
                ui.add(egui::Spinner::new().size(16.0));
                ui.label(RichText::new("Sending one short cleanup request").small());
            }
        });

        if let State::Done(outcome) = &self.state {
            report(ui, outcome, draft.voice.default);
        }
    }
}

/// Which voice the probe runs under. Verbatim everywhere makes no cleanup
/// call, so probing it would only ever report "nothing happened" — Clean
/// exercises the same endpoint, key, and model the user is configuring.
fn probe_voice(draft: &Settings) -> VoiceName {
    match draft.voice.cleanup_voice() {
        VoiceName::Verbatim => VoiceName::Clean,
        other => other,
    }
}

fn report(ui: &mut Ui, outcome: &Outcome, default_voice: VoiceName) {
    match &outcome.result {
        Ok(pass) => {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::icon_text(theme::icons::CHECK).color(theme::success(ui.visuals())));
                ui.label(format!("Cleanup reached {}", pass.model));
                ui.label(RichText::new(format!("{} ms", pass.ms)).monospace().weak());
            });
        }
        Err(detail) => super::form::error_row(ui, detail),
    }
    if default_voice == VoiceName::Verbatim {
        ui.label(
            RichText::new(format!(
                "Tested with the {} voice; your default (verbatim) makes no cleanup call.",
                outcome.voice.label()
            ))
            .small()
            .weak(),
        );
    }
}

/// Run the probe on a named background thread; the UI never blocks a frame.
/// The STT key is resolved here (not on the UI thread) because the inherit
/// path reuses it and keychain reads are OS I/O.
fn spawn(settings: Settings, voice: VoiceName, ctx: egui::Context) -> Receiver<Outcome> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("hark-test-cleanup".to_string())
        .spawn(move || {
            let stt_key = hark_keychain::resolve_key(settings.provider.kind.label());
            let result = cleanup_test(&settings, stt_key.as_deref(), voice).unwrap_or_else(|| {
                Err("No cleanup provider resolves from these settings.".to_string())
            });
            let _ = tx.send(Outcome { voice, result });
            crate::app::wake_ui(&ctx);
        })
        .expect("spawning the cleanup-test thread cannot fail");
    rx
}

/// What actually runs when no override is set: honest about degradation.
fn inherited_line(ui: &mut Ui, draft: &Settings) {
    match hark_config::resolve_cleanup_provider(
        &draft.provider,
        &draft.voice,
        draft.voice.cleanup_voice(),
    ) {
        CleanupResolution::Verbatim => {
            ui.label(
                RichText::new("Verbatim voice: no cleanup call runs.")
                    .small()
                    .weak(),
            );
        }
        CleanupResolution::VerbatimWithWarning { reason } => {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    theme::icon_text(theme::icons::WARNING).color(theme::warning(ui.visuals())),
                );
                ui.label(RichText::new(format!(
                    "{reason} Text is injected as transcribed."
                )));
            });
        }
        CleanupResolution::Resolved(r) => {
            ui.label(
                RichText::new(format!(
                    "Inherited from STT ({}) · {}",
                    draft.provider.kind.label(),
                    r.model
                ))
                .small()
                .weak(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::form;
    use hark_keychain::KeyStatus;

    fn labels(draft: &mut Settings, bufs: &mut FormBufs) -> Vec<String> {
        labels_with_status(draft, bufs, KeyStatus::Stored)
    }

    fn labels_with_status(
        draft: &mut Settings,
        bufs: &mut FormBufs,
        status: KeyStatus,
    ) -> Vec<String> {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.memory_mut(|m| m.set_everything_is_visible(true));
        let mut key = KeySection::with_status("stt", draft.provider.kind.label(), status);
        let saved = draft.clone();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            form::model_endpoint_section(ui, draft, bufs);
            assert!(section(
                ui,
                &saved,
                draft,
                bufs,
                &mut None,
                &mut key,
                &mut CleanupTest::new()
            )
            .is_none());
        });
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn switching_cleanup_presets_cannot_reuse_the_gateway_or_its_settings() {
        for (label, kind, alias) in [
            ("OpenAI", ProviderKind::Openai, ""),
            ("Gemini", ProviderKind::Gemini, "key_account='old-account'"),
        ] {
            let mut draft = Settings::from_toml(&format!(
                "[voice.provider]\nkind='openai-compatible'\nbase_url='https://old.example/v1'\n\
                 model='old-model'\ntemperature=0.7\nreasoning_effort='high'\n{alias}"
            ))
            .unwrap();
            let mut bufs = FormBufs::from_settings(&draft);
            let ctx = egui::Context::default();
            let mut frame = |events| {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        provider_picker(ui, &mut draft, &mut bufs);
                    },
                );
                out.textures_delta.clear();
                out.shapes
                    .into_iter()
                    .find_map(|s| match s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            Some(t.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                    .expect("cleanup preset is selectable")
            };
            let pos = frame(vec![]);
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert_eq!(draft.voice.provider, Some(default_provider(kind)));
            assert!(
                bufs.cleanup_model.is_empty()
                    && bufs.cleanup_base_url.is_empty()
                    && bufs.cleanup_key_account.is_empty()
            );
            let CleanupResolution::Resolved(target) = hark_config::resolve_cleanup_provider(
                &draft.provider,
                &draft.voice,
                VoiceName::Clean,
            ) else {
                panic!("expected the selected preset")
            };
            assert_eq!(
                target.key_source,
                CleanupKeySource::Account(kind.label().into())
            );
            assert_eq!(
                Some(target.base_url),
                default_provider(kind).resolved_base_url()
            );
        }
    }

    #[test]
    fn shared_cleanup_reports_the_cached_speech_key_status() {
        let mut draft =
            Settings::from_toml("[provider]\nkind='openai'\n[voice.provider]\nkind='openai'")
                .unwrap();
        let mut bufs = FormBufs::from_settings(&draft);
        for (status, expected) in [
            (KeyStatus::Stored, "Uses the \"openai\" key stored"),
            (KeyStatus::Missing, "No key stored for \"openai\""),
            (
                KeyStatus::Backend("locked".into()),
                "Can't check the shared \"openai\" key",
            ),
        ] {
            let text = labels_with_status(&mut draft, &mut bufs, status);
            assert!(text.iter().any(|s| s.starts_with(expected)));
        }
    }

    #[test]
    fn gemini_exposes_only_the_inherited_chat_address_and_preserves_a_gateway() {
        let mut draft = Settings::from_toml("[provider]\nkind='gemini'").unwrap();
        let mut bufs = FormBufs::from_settings(&draft);
        let text = labels(&mut draft, &mut bufs);
        assert!(!text.iter().any(|s| s == "Base URL"));
        assert!(text.iter().any(|s| s.ends_with("/v1beta/openai")));
        assert!(draft.provider.base_url.is_none());

        bufs.base_url = "https://gateway.example/chat".into();
        let _ = labels(&mut draft, &mut bufs);
        let CleanupResolution::Resolved(target) =
            hark_config::resolve_cleanup_provider(&draft.provider, &draft.voice, VoiceName::Clean)
        else {
            panic!("expected inherited Gemini cleanup");
        };
        assert_eq!(target.base_url, bufs.base_url);

        draft.voice.provider = Some(default_provider(ProviderKind::Gemini));
        bufs.base_url.clear();
        let explicit = labels(&mut draft, &mut bufs);
        assert!(!explicit.iter().any(|s| s.contains("Gemini chat base URL")));
        assert_eq!(
            draft.provider.base_url.as_deref(),
            Some(target.base_url.as_str())
        );
    }

    #[test]
    fn compatible_model_warning_clears_when_a_model_is_entered() {
        let mut draft = Settings::from_toml(
            "[provider]\nkind='openai-compatible'\nbase_url='https://host.example/v1'\n\
             [voice.provider]\nkind='openai-compatible'\nbase_url='https://api.openai.com/v1'",
        )
        .unwrap();
        let mut bufs = FormBufs::from_settings(&draft);
        let missing = |text: &[String]| text.iter().any(|s| s.contains("requires a chat model"));
        assert!(missing(&labels(&mut draft, &mut bufs)));
        bufs.cleanup_model = "gpt-5-mini".into();
        assert!(!missing(&labels(&mut draft, &mut bufs)));
    }
}
