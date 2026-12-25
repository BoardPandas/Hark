//! Settings > Meetings (plan §4.7): detection, capture, speaker labels and
//! the audio storage cap. Final-pass keys share the provider's keychain
//! account with dictation and write immediately.

use super::keys::{KeyChange, KeySection};
use crate::meeting::MeetingController;
use crate::storage::StorageHandle;
use crate::theme;
use crate::ui::widgets;
use egui::{RichText, Ui};
use hark_config::{AutoDetect, FinalPass, Settings, SystemSource};
use hark_meeting::detect;
use hark_meeting::speakers::NAME_MAX_CHARS;

mod recordings;

pub struct MeetingsSettings {
    deepgram: KeySection,
    gemini: KeySection,
    /// One app id per line, mirrored into `detect_apps`.
    apps: String,
    toggle_key: String,
    recordings: recordings::Recordings,
}

impl MeetingsSettings {
    pub fn new(settings: &Settings) -> Self {
        MeetingsSettings {
            deepgram: KeySection::new(
                "meetings-deepgram",
                hark_pipeline::meeting::DEEPGRAM_ACCOUNT,
            ),
            gemini: KeySection::new("meetings-gemini", "gemini"),
            apps: apps_text(settings),
            toggle_key: settings.meeting.toggle_key.clone().unwrap_or_default(),
            recordings: recordings::Recordings::default(),
        }
    }

    /// Re-seed buffers from the saved model (after Discard).
    pub fn reset(&mut self, settings: &Settings) {
        self.apps = apps_text(settings);
        self.toggle_key = settings.meeting.toggle_key.clone().unwrap_or_default();
    }

    pub(super) fn key_changed(&mut self, change: &KeyChange) {
        self.deepgram.apply_change(change);
        self.gemini.apply_change(change);
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        draft: &mut Settings,
        saved: &Settings,
        mic_devices: &[String],
        meetings: &MeetingController,
        storage: Option<&StorageHandle>,
    ) -> Option<KeyChange> {
        theme::card(ui, |ui| self.general(ui, draft, mic_devices));
        ui.add_space(theme::SECTION_GAP);
        theme::card(ui, |ui| self.shortcut(ui, draft));
        ui.add_space(theme::SECTION_GAP);
        theme::card(ui, |ui| self.detection(ui, draft));
        ui.add_space(theme::SECTION_GAP);
        let change = theme::card(ui, |ui| self.speakers(ui, draft, saved)).inner;
        ui.add_space(theme::SECTION_GAP);
        theme::card(ui, |ui| {
            self.recordings.show(ui, draft, saved, meetings, storage)
        });
        change
    }

    fn shortcut(&mut self, ui: &mut Ui, draft: &mut Settings) {
        ui.label(RichText::new("Start / stop shortcut").text_style(theme::subheading()));
        ui.horizontal(|ui| {
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.toggle_key)
                        .hint_text("Unassigned, e.g. LCtrl+F11")
                        .desired_width(250.0),
                )
                .changed()
            {
                draft.meeting.toggle_key = super::form::none_if_empty(&self.toggle_key);
            }
            if draft.meeting.toggle_key.is_some() && ui.small_button("Clear").clicked() {
                self.toggle_key.clear();
                draft.meeting.toggle_key = None;
            }
        });
        ui.label(RichText::new("Press once to start meeting notes, then again to stop. Leave blank to use the buttons. Use key names such as LCtrl, LAlt, LShift, F11, separated by +.").small().weak());
        if let Err(error) = draft.validate_meeting_shortcut() {
            ui.label(RichText::new(error.to_string()).color(theme::danger(ui.visuals())));
        } else if let Some(chord) = draft
            .meeting
            .toggle_key
            .as_deref()
            .and_then(|s| hark_hotkey::PttChord::parse(s).ok())
        {
            if let Some(why) = chord.rejection() {
                ui.label(RichText::new(why.message()).color(theme::warning(ui.visuals())));
            }
        }
    }

    fn general(&mut self, ui: &mut Ui, draft: &mut Settings, mic_devices: &[String]) {
        let m = &mut draft.meeting;
        ui.label(RichText::new("Meeting notes").text_style(theme::subheading()));
        ui.checkbox(&mut m.enabled, "Take meeting notes")
            .on_hover_text(
                "Records your microphone and the call's audio, with no bot joining the call.",
            );
        ui.checkbox(
            &mut m.live_transcript,
            "Show a live transcript during the call",
        );
        ui.checkbox(
            &mut m.summary,
            "Write notes and guess speaker names after the call (sends the transcript to your \
             text provider)",
        );
        let mut remind = m.consent_reminder && !m.consent_acknowledged;
        if ui
            .checkbox(
                &mut remind,
                "Show the recording consent reminder on the Meetings page",
            )
            .changed()
        {
            set_consent_reminder(m, remind);
        }
        ui.add_space(theme::GAP);
        ui.label(RichText::new("Microphone").strong());
        // Only Windows can see which mic a call app records from.
        let automatic = if cfg!(windows) {
            "Automatic: the mic your call app is using"
        } else {
            "System default microphone"
        };
        let current = m
            .mic_device
            .clone()
            .unwrap_or_else(|| automatic.to_string());
        egui::ComboBox::from_id_salt("meeting-mic")
            .selected_text(current)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut m.mic_device, None, automatic);
                for name in mic_devices {
                    ui.selectable_value(&mut m.mic_device, Some(name.clone()), name);
                }
            });
        ui.label(
            RichText::new(if cfg!(windows) {
                "Automatic records the microphone Teams, Zoom or your browser is using \
                 when the meeting starts. Without a call, it uses the Windows \
                 communications default."
            } else {
                "Choose the same microphone your meeting app uses."
            })
            .small()
            .weak(),
        );
        ui.checkbox(&mut m.echo_cancellation, "Reduce speaker echo")
            .on_hover_text(
                "Uses captured system audio to reduce speaker sound in your microphone recording. \
                 Applies to the next meeting after saving. Leave off for headphones; turn it off \
                 if your voice sounds distorted.",
            );
        ui.add_space(theme::GAP);
        #[cfg(target_os = "macos")]
        {
            ui.label("macOS asks for system audio access when you first start meeting notes. Browser call detection also needs Screen Recording access to read the call window title.");
            crate::macos::settings_button(
                ui,
                "System audio & screen recording settings",
                "Privacy_ScreenCapture",
            );
        }
        ui.label(RichText::new("Other people's audio").strong());
        ui.radio_value(
            &mut m.system_source,
            SystemSource::App,
            "Prefer the detected meeting app's audio",
        );
        ui.radio_value(
            &mut m.system_source,
            SystemSource::All,
            "Prefer all playback except Hark",
        );
        ui.label(
            RichText::new(
                "Manual starts and calls where Hark can't find the app can record other apps too.",
            )
            .small()
            .weak(),
        );
        if cfg!(windows) {
            widgets::small_warning(ui, "When a call app is playing audio, either setting can record everything on that output device, including other apps and notifications.");
        } else if cfg!(target_os = "linux") {
            widgets::small_warning(ui, "If the app has no playback stream when recording starts, Hark can record everything on the default output.");
        }
    }

    fn detection(&mut self, ui: &mut Ui, draft: &mut Settings) {
        let m = &mut draft.meeting;
        ui.label(RichText::new("When a call starts").text_style(theme::subheading()));
        ui.radio_value(&mut m.auto_detect, AutoDetect::Ask, "Ask me");
        ui.radio_value(
            &mut m.auto_detect,
            AutoDetect::Auto,
            "Start taking notes on its own",
        );
        ui.radio_value(
            &mut m.auto_detect,
            AutoDetect::Off,
            "Do nothing (start by hand)",
        );
        ui.add_space(theme::GAP);
        ui.horizontal(|ui| {
            ui.label("Stop after the call has released the mic for");
            ui.add(
                super::preferences::count_editor(&mut m.auto_stop_after_s, 0, 3600)
                    .clamp_existing_to_range(false)
                    .suffix(" s"),
            );
        });
        ui.label(RichText::new("0 = never stop on its own. A meeting you start by hand is never stopped automatically.").small().weak());
        ui.add_space(theme::GAP);
        ui.label(RichText::new("Meeting apps (one per line)").strong());
        if ui
            .add(
                egui::TextEdit::multiline(&mut self.apps)
                    .desired_rows(4)
                    .desired_width(320.0),
            )
            .changed()
        {
            m.detect_apps = apps_from_text(&self.apps);
        }
        if m.detect_apps.is_some() && ui.small_button("Reset to the built-in list").clicked() {
            m.detect_apps = None;
            self.apps = detect::DEFAULT_APPS.join("\n");
        }
        ui.label(RichText::new("Program names (zoom.exe) or packaged app ids. Browsers count only while a meeting tab is open.").small().weak());
    }

    fn speakers(
        &mut self,
        ui: &mut Ui,
        draft: &mut Settings,
        saved: &Settings,
    ) -> Option<KeyChange> {
        let m = &mut draft.meeting;
        ui.label(RichText::new("Speaker labels").text_style(theme::subheading()));
        ui.radio_value(
            &mut m.final_pass,
            FinalPass::Deepgram,
            "Label each speaker with Deepgram after the call",
        );
        ui.radio_value(
            &mut m.final_pass,
            FinalPass::Gemini,
            "Use Gemini after the call (speaker labels per five-minute window)",
        );
        ui.radio_value(
            &mut m.final_pass,
            FinalPass::None,
            "Keep the Me / Them transcript only",
        );
        ui.add_space(theme::GAP);
        ui.horizontal(|ui| {
            ui.label("Your name");
            let field = ui.add(
                egui::TextEdit::singleline(&mut m.your_name)
                    .char_limit(NAME_MAX_CHARS)
                    .hint_text("Shown for Me in new meetings")
                    .desired_width(200.0),
            );
            if field.lost_focus() {
                m.your_name = m.your_name.trim().to_string();
            }
        });
        ui.checkbox(
            &mut m.guess_speaker_names,
            "Guess speaker names from names said in the call",
        );
        ui.label(
            RichText::new(
                "With notes on, your text provider guesses them; otherwise Hark looks for \
                 introductions on this device.",
            )
            .small()
            .weak(),
        );
        if m.final_pass == FinalPass::Gemini {
            let change = self.gemini.show(ui, saved, draft);
            ui.horizontal(|ui| {
                ui.label("Gemini model");
                ui.text_edit_singleline(&mut draft.meeting.gemini_model);
            });
            ui.label(RichText::new("Uploads each audio track in five-minute windows, then requests deletion. Speaker numbers restart in each window. Shares the Gemini key with dictation. Provider charges apply.").small().weak());
            change
        } else if m.final_pass == FinalPass::Deepgram {
            ui.add_space(theme::GAP);
            let change = self.deepgram.show(ui, saved, draft);
            ui.label(
                RichText::new(
                    "About $0.52 per meeting hour on Deepgram, or about $0.67 if the Spellbook has \
                     any terms. Deepgram dictation shares this key. Without it, \
                     meetings keep the Me / Them transcript.",
                )
                .small()
                .weak(),
            );
            change
        } else {
            None
        }
    }
}

fn set_consent_reminder(meeting: &mut hark_config::Meeting, show: bool) {
    meeting.consent_reminder = show;
    if show {
        meeting.consent_acknowledged = false;
    }
}

fn apps_text(settings: &Settings) -> String {
    match &settings.meeting.detect_apps {
        Some(apps) => apps.join("\n"),
        None => detect::DEFAULT_APPS.join("\n"),
    }
}

/// The edited list; `None` when it is exactly the built-in one.
fn apps_from_text(text: &str) -> Option<Vec<String>> {
    let apps: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    let builtin: Vec<String> = detect::DEFAULT_APPS.iter().map(|s| s.to_string()).collect();
    (apps != builtin).then_some(apps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unedited_app_list_stays_the_built_in_one() {
        assert_eq!(apps_from_text(&detect::DEFAULT_APPS.join("\n")), None);
        assert_eq!(
            apps_from_text(" zoom.exe \n\n teams.exe"),
            Some(vec!["zoom.exe".to_string(), "teams.exe".to_string()])
        );
    }

    #[test]
    fn showing_the_consent_reminder_again_rearms_a_dismissed_notice() {
        let mut meeting = hark_config::Meeting {
            consent_acknowledged: true,
            ..Default::default()
        };
        set_consent_reminder(&mut meeting, false);
        assert!(!meeting.consent_reminder);
        set_consent_reminder(&mut meeting, true);
        assert!(meeting.consent_reminder && !meeting.consent_acknowledged);
    }

    #[test]
    fn viewing_detection_settings_preserves_a_long_configured_auto_stop() {
        use hark_keychain::KeyStatus;
        let mut draft = Settings::default();
        draft.meeting.auto_stop_after_s = 7200;
        let mut panel = MeetingsSettings {
            deepgram: KeySection::with_status("meetings-deepgram", "deepgram", KeyStatus::Missing),
            gemini: KeySection::with_status("meetings-gemini", "gemini", KeyStatus::Missing),
            apps: apps_text(&draft),
            toggle_key: String::new(),
            recordings: recordings::Recordings::default(),
        };
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        for frame in 0..8 {
            let mut input = egui::RawInput::default();
            if frame > 0 {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            ctx.run_ui(input, |ui| panel.detection(ui, &mut draft))
                .textures_delta
                .clear();
            assert_eq!(draft.meeting.auto_stop_after_s, 7200, "frame {frame}");
        }
    }
}
