//! Provider, audio, and voice controls for grouped Settings. Advanced
//! endpoint options retain progressive disclosure. Buffers sync into the draft at
//! widget-render time, so the draft is always current when Save reads it.

use super::live_rows;
use crate::theme;
use egui::{CollapsingHeader, Label, RichText, Sense, TextEdit, Ui};
use hark_config::{LiveMode, Provider, ProviderKind, Settings, VoiceName};

/// String buffers behind optional config fields (empty = unset) plus the
/// one-shot flag that force-opens Model & endpoint for custom endpoints.
pub struct FormBufs {
    pub model: String,
    pub base_url: String,
    pub cleanup_model: String,
    pub cleanup_base_url: String,
    pub cleanup_key_account: String,
    force_endpoint_open: bool,
}

impl FormBufs {
    pub fn from_settings(settings: &Settings) -> Self {
        let voice_provider = settings.voice.provider.as_ref();
        FormBufs {
            model: settings.provider.model.clone().unwrap_or_default(),
            base_url: settings.provider.base_url.clone().unwrap_or_default(),
            cleanup_model: voice_provider
                .and_then(|p| p.model.clone())
                .unwrap_or_default(),
            cleanup_base_url: voice_provider
                .and_then(|p| p.base_url.clone())
                .unwrap_or_default(),
            cleanup_key_account: voice_provider
                .and_then(|p| p.key_account.clone())
                .unwrap_or_default(),
            force_endpoint_open: false,
        }
    }
}

/// Empty or whitespace input means "unset, use the default".
pub fn none_if_empty(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(crate) fn inline_error(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.label(theme::icon_text(theme::icons::WARNING).color(theme::danger(ui.visuals())));
        ui.label(RichText::new(text).small());
    });
}

pub(crate) fn subhead(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).text_style(theme::subheading()));
}

/// The provider kinds this build can actually run.
///
/// Gemini is omitted from a `--no-default-features` build: without the
/// `live-stt` feature there is no WebSocket client linked in, so offering
/// the option would produce a provider that fails on the first dictation
/// rather than one that is simply absent.
pub fn provider_choices() -> Vec<(ProviderKind, &'static str)> {
    let mut choices = vec![
        (ProviderKind::Deepgram, "Deepgram"),
        (ProviderKind::Openai, "OpenAI"),
    ];
    if live_rows::LIVE_BUILD {
        choices.push((ProviderKind::Gemini, "Gemini"));
    }
    choices.push((ProviderKind::OpenaiCompatible, "OpenAI-compatible"));
    choices
}

/// Provider kind radio row, plus the selected provider's option row. Returns
/// true when the kind or OpenAI's Live transcribe toggle changed.
pub fn provider_section(ui: &mut Ui, draft: &mut Settings, bufs: &mut FormBufs) -> bool {
    subhead(ui, "Speech to text");
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (kind, label) in provider_choices() {
            let radio = ui.radio_value(&mut draft.provider.kind, kind, label);
            changed |= radio.changed();
            // Lazy: the line is only built while the radio is hovered.
            radio.on_hover_ui(|ui| {
                ui.label(super::provider_help::describe(kind));
            });
        }
    });
    if changed {
        // A model or URL typed for the previous provider almost certainly
        // does not exist on the new one; fall back to the per-kind default.
        // Live transcribe is OpenAI's alone, so it starts off again too.
        bufs.model.clear();
        bufs.base_url.clear();
        draft.provider.model = None;
        draft.provider.base_url = None;
        draft.provider.live = false;
        if draft.provider.kind == ProviderKind::OpenaiCompatible {
            bufs.force_endpoint_open = true;
        }
    }
    if draft.provider.kind == ProviderKind::Gemini {
        live_rows::live_mode_row(ui, draft);
    }
    if live_rows::offers_live_transcribe(draft.provider.kind) {
        // A different transport and model: an earlier Test connection pass
        // no longer speaks for this one.
        changed |= live_rows::live_transcribe_row(ui, draft, &mut bufs.model);
    }
    changed
}

/// Collapsed by default; auto-opened when a custom endpoint needs its URL.
pub fn model_endpoint_section(ui: &mut Ui, draft: &mut Settings, bufs: &mut FormBufs) {
    let force_open = bufs.force_endpoint_open.then_some(true);
    bufs.force_endpoint_open = false;
    let custom = draft.provider.kind == ProviderKind::OpenaiCompatible;
    // egui ids a header by its label; the salt keeps the open state when it changes.
    CollapsingHeader::new(super::provider_help::model_header(custom))
        .id_salt("stt-model-endpoint")
        .default_open(custom)
        .open(force_open)
        .show(ui, |ui| {
            if !custom {
                ui.label(
                    RichText::new("Leave blank to use the recommended model.")
                        .small()
                        .weak(),
                );
            }
            let default_model = Provider {
                kind: draft.provider.kind,
                ..Default::default()
            }
            .resolved_model();
            ui.label(RichText::new("Model").weak());
            if live_rows::model_is_fixed(&draft.provider) {
                // Read-only while Live transcribe is on: the batch pin in
                // `bufs.model` is left alone, so it returns with the toggle.
                let live_model = draft
                    .provider
                    .live_transcribe_model()
                    .unwrap_or_else(|| hark_config::OPENAI_LIVE_MODEL.to_string());
                ui.label(RichText::new(format!("{live_model} (Live transcribe)")).weak());
            } else {
                ui.add(
                    TextEdit::singleline(&mut bufs.model)
                        .hint_text(format!("{default_model} (default)")),
                );
                draft.provider.model = none_if_empty(&bufs.model);
            }

            ui.label(RichText::new("Base URL").weak());
            let hint = if custom {
                "https://host/v1 (required)".to_string()
            } else {
                Provider {
                    kind: draft.provider.kind,
                    ..Default::default()
                }
                .resolved_base_url()
                .map(|url| format!("{url} (default)"))
                .unwrap_or_default()
            };
            ui.add(TextEdit::singleline(&mut bufs.base_url).hint_text(hint));
            draft.provider.base_url = none_if_empty(&bufs.base_url);
            if custom && draft.provider.base_url.is_none() {
                inline_error(ui, "OpenAI-compatible endpoints need a base URL.");
            }
        });
}

/// Shown in the picker for "use whatever the OS picks".
const DEFAULT_MIC_LABEL: &str = "System default";

/// Microphone picker. `devices` is the list enumerated off the UI thread and
/// cached by the page; `on_refresh` is set true when the user asks to re-scan
/// (a mic plugged in after the page opened). The chosen device applies on the
/// next Save, like every other field here.
pub fn mic_section(
    ui: &mut Ui,
    draft: &mut Settings,
    devices: &[String],
    level: Option<f32>,
    comms_default: Option<&str>,
) -> bool {
    subhead(ui, "Microphone");
    let selected = draft.audio.input_device.clone();
    let selected_text = selected.as_deref().unwrap_or(DEFAULT_MIC_LABEL);
    let mut refresh = false;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("mic-picker")
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut draft.audio.input_device, None, DEFAULT_MIC_LABEL);
                for name in devices {
                    // Windows keeps a second capture default for communications
                    // apps, and cpal never asks for it. If the user set their
                    // headset there — every headset guide says to — Teams gets
                    // the headset and Hark gets the built-in array mic. Naming
                    // it turns an invisible mismatch into an obvious one.
                    let label = if comms_default == Some(name.as_str()) {
                        format!("{name}  — used by Teams/Zoom")
                    } else {
                        name.clone()
                    };
                    ui.selectable_value(&mut draft.audio.input_device, Some(name.clone()), label);
                }
                // A configured device that is not currently enumerated (mic
                // unplugged) stays selectable so opening the picker cannot
                // silently reset the choice; capture falls back to the
                // default until it returns.
                if let Some(name) = &selected {
                    if !devices.iter().any(|d| d == name) {
                        ui.selectable_value(
                            &mut draft.audio.input_device,
                            Some(name.clone()),
                            format!("{name} (not connected)"),
                        );
                    }
                }
            });
        if ui
            .button("Rescan")
            .on_hover_text("Re-scan for microphones plugged in since this page opened")
            .clicked()
        {
            refresh = true;
        }
    });
    ui.label(
        RichText::new("Falls back to the system default if the chosen microphone is unavailable.")
            .small()
            .weak(),
    );
    if let Some(peak) = level {
        input_meter(ui, peak);
    }
    refresh
}

/// How loud the live input is, in the terms a user can act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputLevel {
    /// Nothing arriving at all: wrong device, or muted.
    Silent,
    /// Arriving, but too quiet to transcribe reliably.
    TooQuiet,
    Good,
    /// Loud enough to clip, which destroys consonants.
    Hot,
}

/// Classify a peak amplitude (0..=1) into a band. Pure: the thresholds are the
/// whole content of the meter, so they are worth testing directly.
pub fn classify_level(peak: f32) -> InputLevel {
    match peak {
        p if p < 0.005 => InputLevel::Silent,
        p if p < 0.05 => InputLevel::TooQuiet,
        p if p < 0.95 => InputLevel::Good,
        _ => InputLevel::Hot,
    }
}

/// The level advice, which has to name a control panel that exists. "Windows
/// sound settings" on a Linux desktop is worse than no advice at all: it sends
/// the user looking for something that is not there. Spelled out per platform
/// rather than assembled from fragments — two extra lines beats a helper that
/// has to be read twice to see which sentence it builds.
#[cfg(target_os = "linux")]
const TOO_QUIET: &str =
    "Very quiet — move closer, or raise the input level in your sound settings.";
#[cfg(target_os = "linux")]
const TOO_LOUD: &str = "Too loud — lower the input level in your sound settings.";

#[cfg(target_os = "macos")]
const TOO_QUIET: &str = "Very quiet — move closer, or raise the level in System Settings › Sound.";
#[cfg(target_os = "macos")]
const TOO_LOUD: &str = "Too loud — lower the level in System Settings › Sound.";

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const TOO_QUIET: &str = "Very quiet — move closer, or raise the level in Windows sound settings.";
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
const TOO_LOUD: &str = "Too loud — lower the level in Windows sound settings.";

/// A live input meter under the picker.
///
/// This exists so "Hark can't hear me" becomes something the user can see
/// rather than guess at: a bar that does not move names the wrong device, and
/// one that barely moves names a level problem. Without it the only feedback is
/// dictation silently doing nothing, which is indistinguishable from a bug.
fn input_meter(ui: &mut Ui, peak: f32) {
    let band = classify_level(peak);
    let (color, note) = match band {
        InputLevel::Silent => (
            ui.visuals().weak_text_color(),
            "No input — is this the right microphone?",
        ),
        InputLevel::TooQuiet => (theme::warning(ui.visuals()), TOO_QUIET),
        InputLevel::Good => (theme::success(ui.visuals()), "Good level."),
        InputLevel::Hot => (theme::danger(ui.visuals()), TOO_LOUD),
    };
    ui.add_space(6.0);
    // Amplitude is linear but hearing is not; a square root gives the quiet end
    // enough of the bar to be readable, which is the end that matters here.
    ui.add(
        egui::ProgressBar::new(peak.clamp(0.0, 1.0).sqrt())
            .desired_width(240.0)
            .desired_height(6.0)
            .fill(color),
    );
    ui.label(RichText::new(note).small().weak());
    // eframe can still paint Settings after Hark closes to the tray.
    if !crate::window_behavior::hidden_in_tray(ui.ctx()) {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }
}

/// Every publicly selectable voice, in display order. Shared with the tray
/// menu's radio group, so the two pickers can never drift apart. Secret voices
/// (see [`SECRET_VOICES`]) are deliberately excluded so they never surface in
/// the tray.
pub(crate) const VOICES: [VoiceName; 10] = [
    VoiceName::Verbatim,
    VoiceName::Grammar,
    VoiceName::Clean,
    VoiceName::Professional,
    VoiceName::Casual,
    VoiceName::Notes,
    VoiceName::Concise,
    VoiceName::Direct,
    VoiceName::Plain,
    VoiceName::Custom,
];

/// Voices revealed only once the heading unlock is triggered.
pub(crate) const SECRET_VOICES: [VoiceName; 1] = [VoiceName::Pirate];

/// Heading clicks needed to reveal [`SECRET_VOICES`] in the dropdown.
const SECRET_UNLOCK_CLICKS: u32 = 11;

/// The voices the settings dropdown offers: always [`VOICES`], plus the secret
/// set once the click count crosses the threshold or one is already selected
/// (so a saved secret voice stays visible and re-selectable after a restart).
pub(crate) fn selectable_voices(clicks: u32, current: VoiceName) -> Vec<VoiceName> {
    let mut voices = VOICES.to_vec();
    if clicks >= SECRET_UNLOCK_CLICKS || SECRET_VOICES.contains(&current) {
        voices.extend(SECRET_VOICES);
    }
    voices
}

pub fn voice_section(ui: &mut Ui, draft: &mut Settings, secret_clicks: &mut u32) {
    // The heading doubles as a hidden unlock: it looks exactly like every other
    // subhead but senses clicks. `*secret_clicks` never resets during a session.
    ui.add_space(8.0);
    if ui
        .add(
            Label::new(RichText::new("Voice").text_style(theme::subheading()))
                .sense(Sense::click()),
        )
        .clicked()
    {
        *secret_clicks = secret_clicks.saturating_add(1);
    }
    egui::ComboBox::from_id_salt("voice-picker")
        .selected_text(voice_display(draft.voice.default))
        .show_ui(ui, |ui| {
            for name in selectable_voices(*secret_clicks, draft.voice.default) {
                ui.selectable_value(&mut draft.voice.default, name, voice_display(name));
            }
        });
    if draft.voice.default == VoiceName::Custom {
        ui.label(RichText::new("Custom prompt").weak());
        ui.add(
            TextEdit::multiline(&mut draft.voice.custom_prompt)
                .desired_rows(3)
                .hint_text("Rewrite the transcript as..."),
        );
        if draft.voice.custom_prompt.trim().is_empty() {
            inline_error(ui, "The custom voice needs a prompt.");
        }
    }
    // Picking Verbatim here does nothing while Smart is on, and that is
    // exactly the setting someone reaches for when Smart rewrites their words.
    if smart_replaces_voice(draft) {
        inline_error(
            ui,
            "Gemini's Smart transcript is on, so this voice does not run and Gemini rewrites \
             your words itself. For your words as spoken, set Speech to text \u{2192} \
             Transcript to Verbatim.",
        );
    }
}

/// Whether Gemini Live's SMART mode will clean the text in place of the voice.
fn smart_replaces_voice(draft: &Settings) -> bool {
    draft.provider.kind == ProviderKind::Gemini
        && draft.provider.live_mode == LiveMode::Smart
        && draft.local_stt.mode != hark_config::LocalMode::Primary
}

pub(crate) fn voice_display(name: VoiceName) -> &'static str {
    match name {
        VoiceName::Verbatim => "Verbatim",
        VoiceName::Grammar => "Grammar",
        VoiceName::Clean => "Clean",
        VoiceName::Professional => "Professional",
        VoiceName::Casual => "Casual",
        VoiceName::Notes => "Notes",
        VoiceName::Concise => "Concise",
        VoiceName::Direct => "Direct",
        VoiceName::Plain => "Plain",
        VoiceName::Pirate => "Pirate",
        VoiceName::Custom => "Custom",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn input_meter_repaint_pauses_in_tray_and_resumes_on_show() {
        let ctx = egui::Context::default();
        let observed = Arc::new(Mutex::new(Vec::new()));
        ctx.set_repaint_observer({
            let observed = Arc::clone(&observed);
            move |info| {
                if info.viewport_id == egui::ViewportId::ROOT && !info.delay.is_zero() {
                    observed.lock().unwrap().push(info.delay);
                }
            }
        });
        let meter_requests = |focused| {
            let mut input = egui::RawInput::default();
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .focused = focused;
            ctx.run_ui(input, |ui| input_meter(ui, 0.2))
                .textures_delta
                .clear();
            std::mem::take(&mut *observed.lock().unwrap())
        };

        let interval = Duration::from_millis(50);
        assert_eq!(meter_requests(None), [interval]);
        let mut close = egui::RawInput::default();
        close
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let _ = ctx.run_logic(&close, |ctx| {
            assert!(crate::window_behavior::Behavior::default().handle_close(
                ctx,
                &hark_config::General::default(),
                true,
            ));
        });
        assert!(meter_requests(Some(false)).is_empty());
        // Wayland can leave the window visible and focused after a tray hide.
        assert_eq!(meter_requests(Some(true)), [interval]);

        crate::window_behavior::set_shown(&ctx, true);
        assert_eq!(meter_requests(Some(false)), [interval]);
    }

    #[test]
    fn gemini_is_offered_exactly_when_this_build_can_run_it() {
        let has_gemini = provider_choices()
            .iter()
            .any(|(kind, _)| *kind == ProviderKind::Gemini);
        assert_eq!(has_gemini, cfg!(feature = "live-stt"));
    }

    #[test]
    fn the_custom_endpoint_stays_last_in_the_picker() {
        // It is the escape hatch, not a peer of the named presets.
        let choices = provider_choices();
        assert_eq!(choices.last().unwrap().0, ProviderKind::OpenaiCompatible);
    }

    #[test]
    fn the_picker_offers_no_row_for_groq_or_a_second_openai() {
        // Groq is gone (schema 7 migrates it), and OpenAI Live is a toggle on
        // the OpenAI row, not a row of its own with its own key.
        let labels: Vec<&str> = provider_choices().iter().map(|(_, l)| *l).collect();
        let expected: &[&str] = if cfg!(feature = "live-stt") {
            &["Deepgram", "OpenAI", "Gemini", "OpenAI-compatible"]
        } else {
            &["Deepgram", "OpenAI", "OpenAI-compatible"]
        };
        assert_eq!(labels, expected);
    }

    #[test]
    fn the_voice_warns_only_when_smart_will_actually_replace_it() {
        let smart = |extra: &str| {
            Settings::from_toml(&format!(
                "[provider]\nkind = \"gemini\"\nlive_mode = \"smart\"\n{extra}"
            ))
            .unwrap()
        };
        assert!(smart_replaces_voice(&smart("")));
        // On-device primary never opens a Gemini session, so the voice runs.
        assert!(!smart_replaces_voice(&smart(
            "[local_stt]\nmode = \"primary\""
        )));
        let verbatim = Settings::from_toml("[provider]\nkind = \"gemini\"").unwrap();
        assert!(!smart_replaces_voice(&verbatim));
    }

    #[test]
    fn empty_and_whitespace_inputs_mean_unset() {
        assert_eq!(none_if_empty(""), None);
        assert_eq!(none_if_empty("   "), None);
        assert_eq!(none_if_empty(" nova-3 "), Some("nova-3".to_string()));
    }

    #[test]
    fn buffers_seed_from_existing_settings() {
        let settings = Settings::from_toml(
            "[provider]\nkind = \"openai-compatible\"\nbase_url = \"https://llm.local/v1\"\n\
             model = \"whisper-1\"",
        )
        .unwrap();
        let bufs = FormBufs::from_settings(&settings);
        assert_eq!(bufs.model, "whisper-1");
        assert_eq!(bufs.base_url, "https://llm.local/v1");
        assert_eq!(bufs.cleanup_model, "");
    }

    #[test]
    fn every_voice_has_a_display_name_matching_its_config_label() {
        for name in VOICES.into_iter().chain(SECRET_VOICES) {
            assert_eq!(voice_display(name).to_lowercase(), name.label());
        }
    }

    #[test]
    fn secret_voices_are_hidden_until_unlocked_then_stay_visible_if_selected() {
        // Locked: only the public set, and Pirate is not in it.
        let locked = selectable_voices(0, VoiceName::Clean);
        assert_eq!(locked, VOICES.to_vec());
        assert!(!locked.contains(&VoiceName::Pirate));

        // One click short of the threshold is still locked.
        assert!(
            !selectable_voices(SECRET_UNLOCK_CLICKS - 1, VoiceName::Clean)
                .contains(&VoiceName::Pirate)
        );

        // At the threshold the secret voices appear.
        assert!(
            selectable_voices(SECRET_UNLOCK_CLICKS, VoiceName::Clean).contains(&VoiceName::Pirate)
        );

        // Already-selected secret voice stays offered even with no clicks (a
        // saved Pirate config must remain re-selectable after a restart).
        assert!(selectable_voices(0, VoiceName::Pirate).contains(&VoiceName::Pirate));
    }

    #[test]
    fn input_level_bands_cover_the_range_in_order() {
        assert_eq!(classify_level(0.0), InputLevel::Silent);
        assert_eq!(classify_level(0.004), InputLevel::Silent);
        assert_eq!(classify_level(0.02), InputLevel::TooQuiet);
        assert_eq!(classify_level(0.3), InputLevel::Good);
        assert_eq!(classify_level(0.99), InputLevel::Hot);
        assert_eq!(classify_level(1.0), InputLevel::Hot);
    }

    /// The band a user sits in when they say "it only works if I lean in":
    /// audible, but under the level a recognizer wants.
    #[test]
    fn a_quiet_but_present_signal_reads_as_too_quiet_not_silent() {
        assert_eq!(classify_level(0.01), InputLevel::TooQuiet);
        assert_eq!(classify_level(0.049), InputLevel::TooQuiet);
    }
}
