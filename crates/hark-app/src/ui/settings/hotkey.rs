//! The push-to-talk and paste-last shortcut controls, and the recording box
//! and chord field every shortcut shares. Lives beside
//! `capture.rs` (which owns the recording state) rather than in `form.rs`,
//! because shortcut recording is a small interaction of its own rather than a
//! row of fields.

use super::capture::{is_suppressed_windows_paste_known, CaptureTarget, HotkeyCapture};
use super::form::subhead;
use crate::pipeline::PipelineController;
use crate::theme;
use crate::ui::widgets::{inline_error, small_warning};
use egui::{RichText, TextEdit, Ui};
use hark_config::Settings;

/// The shortcut a fresh install ships with, and what "Reset" restores.
fn default_ptt_key() -> String {
    hark_config::Hotkey::default().ptt_key
}

/// Push-to-talk, paste-last and edit shortcuts. Chords are *recorded*, not
/// typed: clicking a field captures held keys through the same low-level hook
/// the pipeline uses (egui's own input can't tell left from right modifiers or
/// reliably see the Win key), and the combination is committed once every key
/// has been let go.
pub fn section(
    ui: &mut Ui,
    draft: &mut Settings,
    capture: &mut HotkeyCapture,
    pipeline: &mut PipelineController,
) -> Option<CaptureTarget> {
    let recording_ptt = capture.recording_target() == Some(CaptureTarget::PushToTalk);
    let ptt_action = push_to_talk_section(ui, draft, capture, pipeline);
    ui.add_space(theme::GAP);
    ui.separator();
    ui.add_space(theme::GAP);
    let paste_action = paste_last_section(ui, draft, capture, pipeline);
    ui.add_space(theme::GAP);
    ui.separator();
    ui.add_space(theme::GAP);
    let edit_action = super::edit_shortcut::section(ui, draft, capture, pipeline);
    // A frame that finishes a push-to-talk recording cannot also start another.
    if recording_ptt && capture.recording_target().is_none() {
        None
    } else {
        ptt_action.or(paste_action).or(edit_action)
    }
}

fn push_to_talk_section(
    ui: &mut Ui,
    draft: &mut Settings,
    capture: &mut HotkeyCapture,
    pipeline: &mut PipelineController,
) -> Option<CaptureTarget> {
    subhead(ui, "Push-to-talk");

    if capture.recording_target() == Some(CaptureTarget::PushToTalk) {
        recording_box(
            ui,
            capture,
            pipeline,
            "Let go of everything to set it. Hold a modifier with any key, or pick an F-key — Esc to cancel.",
            |chord| draft.hotkey.ptt_key = chord,
        );
        return None;
    }

    let mut action = None;
    let typing = capture.typing(CaptureTarget::PushToTalk);
    ui.horizontal(|ui| {
        if typing {
            ui.add(
                TextEdit::singleline(&mut draft.hotkey.ptt_key)
                    .hint_text(default_ptt_key())
                    .desired_width(160.0),
            );
        } else {
            let shortcut = hark_hotkey::pretty_chord(&draft.hotkey.ptt_key);
            if chord_display(ui, &shortcut, false).clicked() {
                action = Some(CaptureTarget::PushToTalk);
            }
        }
        if hark_hotkey::capture_supported()
            && ui
                .button(if typing { "Record" } else { "Change" })
                .on_hover_text("Press and hold the keys you want; Hark captures them")
                .clicked()
        {
            action = Some(CaptureTarget::PushToTalk);
        }
        if draft.hotkey.ptt_key != default_ptt_key()
            && ui
                .button("Reset")
                .on_hover_text(format!(
                    "Back to {}",
                    hark_hotkey::pretty_chord(&default_ptt_key())
                ))
                .clicked()
        {
            draft.hotkey.ptt_key = default_ptt_key();
        }
    });

    if let Some(notice) = capture.notice_for(CaptureTarget::PushToTalk) {
        inline_error(ui, notice);
    }
    match hark_hotkey::PttChord::parse(&draft.hotkey.ptt_key) {
        Ok(chord) => match chord.rejection() {
            Some(why) => small_warning(ui, why.message()),
            None => {
                ui.label(
                    RichText::new("Hold these keys together to dictate; release to inject.")
                        .small()
                        .weak(),
                );
                if let Some(known) = chord.known_shortcut() {
                    small_warning(ui, known.message());
                }
            }
        },
        Err(e) => inline_error(ui, &e.to_string()),
    }

    if hark_hotkey::capture_supported() {
        let link = if typing {
            "Record it instead"
        } else {
            "Type it instead"
        };
        if ui.link(RichText::new(link).small()).clicked() {
            capture.toggle_typing(CaptureTarget::PushToTalk);
        }
    }
    hands_free_row(ui, draft);
    action
}

fn hands_free_row(ui: &mut Ui, draft: &mut Settings) {
    ui.add_space(theme::ROW_GAP);
    ui.checkbox(
        &mut draft.hotkey.hands_free,
        "Double-tap to talk hands-free",
    );
    ui.label(
        RichText::new(format!(
            "Keeps recording with the keys up. Tap the shortcut again to stop and insert, or \
             press Esc to throw the recording away. It stops by itself after {}.",
            spoken_seconds(draft.audio.max_hold_s)
        ))
        .small()
        .weak(),
    );
}

fn spoken_seconds(seconds: u32) -> String {
    let (count, unit) = if seconds >= 60 && seconds.is_multiple_of(60) {
        (seconds / 60, "minute")
    } else {
        (seconds, "second")
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

fn paste_last_section(
    ui: &mut Ui,
    draft: &mut Settings,
    capture: &mut HotkeyCapture,
    pipeline: &mut PipelineController,
) -> Option<CaptureTarget> {
    subhead(ui, "Paste last dictation");

    let auto_default = draft.hotkey.default_paste_last_key();

    if capture.recording_target() == Some(CaptureTarget::PasteLast) {
        recording_box(
            ui,
            capture,
            pipeline,
            "Let go of everything to set it. Pick a shortcut your other apps don’t use. Esc to cancel.",
            |chord| {
                // Keep linked to push-to-talk + V when the user records the default.
                if auto_default.as_deref() == Some(chord.as_str()) {
                    draft.hotkey.paste_last_key = None;
                } else {
                    draft.hotkey.paste_last_key = Some(chord);
                }
            },
        );
        return None;
    }

    let mut action = None;
    let typing = capture.typing(CaptureTarget::PasteLast);
    let effective = draft.hotkey.effective_paste_last_key();
    let mut resolved = draft.effective_paste_last_chord();

    ui.horizontal(|ui| {
        if typing {
            let mut text = match (&draft.hotkey.paste_last_key, &resolved) {
                (Some(raw), _) => raw.clone(),
                (None, Ok(Some(chord))) => chord.to_string(),
                _ => String::new(),
            };
            let hint = match auto_default.as_deref() {
                Some(_) if matches!(resolved, Ok(None)) && effective.is_some() => "Unassigned",
                Some(raw) => raw,
                None => "Unassigned, e.g. F13",
            };
            if ui
                .add(
                    TextEdit::singleline(&mut text)
                        .id_salt("paste-last-key-input")
                        .hint_text(hint)
                        .desired_width(160.0),
                )
                .changed()
            {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    draft.hotkey.paste_last_key = Some(String::new());
                } else if auto_default.as_deref() == Some(trimmed) {
                    draft.hotkey.paste_last_key = None;
                } else {
                    draft.hotkey.paste_last_key = Some(text);
                }
                resolved = draft.effective_paste_last_chord();
            }
        } else {
            let (label, empty) = match &resolved {
                Ok(Some(chord)) => (chord.pretty(), false),
                Ok(None) => ("Unassigned".to_string(), true),
                Err(_) => (
                    hark_hotkey::pretty_chord(effective.as_deref().unwrap_or_default()),
                    false,
                ),
            };
            if chord_display(ui, &label, empty).clicked() {
                action = Some(CaptureTarget::PasteLast);
            }
        }

        if hark_hotkey::capture_supported()
            && ui
                .button(if typing { "Record" } else { "Change" })
                .on_hover_text("Press and hold the keys you want; Hark captures them")
                .clicked()
        {
            action = Some(CaptureTarget::PasteLast);
        }

        if effective.is_some()
            && ui
                .button("Clear")
                .on_hover_text("Disable the paste-last shortcut")
                .clicked()
        {
            draft.hotkey.paste_last_key = Some(String::new());
            resolved = Ok(None);
        }

        if draft.hotkey.paste_last_key.is_some() {
            let hover = match &auto_default {
                Some(def) => format!(
                    "Back to {} (push-to-talk + V)",
                    hark_hotkey::pretty_chord(def)
                ),
                None => "Use the default (currently unassigned)".to_string(),
            };
            if ui.button("Reset").on_hover_text(hover).clicked() {
                draft.hotkey.paste_last_key = None;
                resolved = draft.effective_paste_last_chord();
            }
        }
    });

    if let Some(notice) = capture.notice_for(CaptureTarget::PasteLast) {
        inline_error(ui, notice);
    }

    match resolved {
        Err(err) => inline_error(ui, &err.to_string()),
        Ok(Some(chord)) => match chord.paste_last_rejection() {
            Some(why) => small_warning(ui, why.message()),
            None => {
                if chord.paste_last_passes_input() {
                    small_warning(ui, "The focused app also receives V and may type a character or paste the clipboard. Choose a shortcut without V to avoid this.");
                }
                let desc = if draft.hotkey.paste_last_key.is_none() {
                    "Re-pastes your last dictation without overwriting your clipboard (follows push-to-talk + V)."
                } else {
                    "Re-pastes your last dictation at the cursor without overwriting your clipboard."
                };
                ui.label(RichText::new(desc).small().weak());
                if let Some(known) = chord
                    .known_shortcut()
                    .filter(|k| !is_suppressed_windows_paste_known(k))
                {
                    small_warning(ui, known.message());
                }
            }
        },
        Ok(None) => {
            let desc = if auto_default.is_none() {
                "Push-to-talk + V isn't available for this chord. Click Change to set a custom shortcut."
            } else if draft.hotkey.paste_last_key.is_some() {
                "Unassigned. Click Change to set a shortcut, or Reset to follow push-to-talk + V."
            } else {
                "Push-to-talk + V conflicts with the meeting shortcut. Choose a different shortcut for Paste last dictation."
            };
            ui.label(RichText::new(desc).small().weak());
        }
    }

    if hark_hotkey::capture_supported() {
        let link = if typing {
            "Record it instead"
        } else {
            "Type it instead"
        };
        if ui.link(RichText::new(link).small()).clicked() {
            capture.toggle_typing(CaptureTarget::PasteLast);
        }
    }
    action
}

/// The live prompt shown while the hook is capturing. Escape cancels, matching
/// every other shortcut recorder; the button is there for anyone who does not
/// know that.
pub(super) fn recording_box(
    ui: &mut Ui,
    capture: &mut HotkeyCapture,
    pipeline: &mut PipelineController,
    hint: &str,
    apply: impl FnOnce(String),
) {
    capture.poll_with(pipeline, apply);

    egui::Frame::default()
        .fill(theme::surface(ui.visuals()))
        .stroke(egui::Stroke::new(1.0, theme::accent(ui.visuals())))
        .corner_radius(8)
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            let held = capture.held_display();
            let nothing_held = held.is_empty();
            if nothing_held {
                ui.label(
                    RichText::new("Press and hold your shortcut keys...")
                        .text_style(theme::subheading()),
                );
            } else {
                ui.label(
                    RichText::new(held)
                        .text_style(theme::subheading())
                        .color(theme::accent(ui.visuals())),
                );
            }
            ui.label(RichText::new(hint).small().weak());
            if let Some(known) = capture.held_collision() {
                ui.add_space(4.0);
                small_warning(ui, known.message());
            }
            if let Some(rejected) = capture.rejected() {
                ui.add_space(4.0);
                small_warning(ui, rejected.message());
            }
            let c = capture.counts();
            if nothing_held && c.hook + c.polled > 0 {
                ui.label(
                    RichText::new(format!(
                        "{} key events seen ({} from the keyboard hook, {} from the \
                         key-state scan)",
                        c.hook + c.polled,
                        c.hook,
                        c.polled
                    ))
                    .small()
                    .weak(),
                );
            }
        });

    let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if ui.button("Cancel").clicked() || escaped {
        capture.cancel(pipeline);
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(250));
}

/// The current chord rendered as a clickable field. Looks like the read-only
/// value it is, but senses clicks so the whole control is the record affordance.
pub(super) fn chord_display(ui: &mut Ui, shortcut: &str, weak: bool) -> egui::Response {
    let text = if weak {
        RichText::new(shortcut).weak()
    } else {
        RichText::new(shortcut)
    };
    let response = ui.add_sized(
        [180.0, 24.0],
        egui::Button::new(text)
            .fill(theme::surface(ui.visuals()))
            .stroke(ui.visuals().widgets.inactive.bg_stroke),
    );
    response.on_hover_text("Click to record a new shortcut")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_free_is_off_until_chosen_and_says_when_it_stops_by_itself() {
        let mut draft = Settings::default();
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let texts = |draft: &mut Settings| {
            let mut output = ctx.run_ui(Default::default(), |ui| hands_free_row(ui, draft));
            output.textures_delta.clear();
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect::<String>()
        };
        assert!(texts(&mut draft).contains("after 2 minutes."));
        assert!(!draft.hotkey.hands_free, "drawing the row changes nothing");
        for (seconds, said) in [(60, "1 minute."), (90, "90 seconds."), (1, "1 second.")] {
            draft.audio.max_hold_s = seconds;
            assert!(texts(&mut draft).contains(said), "{seconds}");
        }
    }

    #[test]
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn risky_paste_last_is_unassigned_by_default_and_warns_when_explicit() {
        let mut draft = Settings::from_toml("[hotkey]\nptt_key = \"F14\"").unwrap();
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut capture = HotkeyCapture::default();
        let mut pipeline = PipelineController::with_last_text(None, None);
        for explicit in [false, true] {
            draft.hotkey.paste_last_key = explicit.then(|| "F14+V".to_string());
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let _ = paste_last_section(ui, &mut draft, &mut capture, &mut pipeline);
            });
            output.textures_delta.clear();
            let labels = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(labels.contains(&"Unassigned"), !explicit);
            assert_eq!(
                labels
                    .iter()
                    .any(|s| s.contains("focused app also receives V")),
                explicit
            );
            assert_eq!(labels.iter().any(|s| s.contains("Re-pastes")), explicit);
        }
    }

    #[test]
    fn meeting_conflict_shows_automatic_paste_last_as_unassigned() {
        let mut draft = Settings::from_toml(
            "[hotkey]\nptt_key = \"LCtrl+LWin\"\n[meeting]\ntoggle_key = \"LWin+V\"",
        )
        .unwrap();
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut capture = HotkeyCapture::default();
        let mut pipeline = PipelineController::with_last_text(None, None);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let _ = paste_last_section(ui, &mut draft, &mut capture, &mut pipeline);
        });
        output.textures_delta.clear();
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(labels.contains(&"Unassigned"));
        assert!(labels
            .iter()
            .any(|s| s.contains("conflicts with the meeting shortcut")));
        assert!(!labels.iter().any(|s| s.contains("Re-pastes")));
    }
}
