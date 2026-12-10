//! The push-to-talk and paste-last shortcut controls. Lives beside
//! `capture.rs` (which owns the recording state) rather than in `form.rs`,
//! because shortcut recording is a small interaction of its own rather than a
//! row of fields.

use super::capture::{
    is_suppressed_windows_paste_known, CaptureTarget, HotkeyAction, HotkeyCapture,
};
use super::form::{inline_error, subhead};
use crate::pipeline::PipelineController;
use crate::theme;
use egui::{RichText, TextEdit, Ui};
use hark_config::Settings;

/// The shortcut a fresh install ships with, and what "Reset" restores.
fn default_ptt_key() -> String {
    hark_config::Hotkey::default().ptt_key
}

/// Push-to-talk and Paste-last-dictation shortcuts. Chords are *recorded*, not
/// typed: clicking a field captures held keys through the same low-level hook
/// the pipeline uses (egui's own input can't tell left from right modifiers or
/// reliably see the Win key), and the combination is committed once every key
/// has been let go.
pub fn section(
    ui: &mut Ui,
    draft: &mut Settings,
    capture: &mut HotkeyCapture,
    pipeline: &mut PipelineController,
) -> HotkeyAction {
    let ptt_action = push_to_talk_section(ui, draft, capture, pipeline);
    ui.add_space(theme::GAP);
    ui.separator();
    ui.add_space(theme::GAP);
    let paste_action = paste_last_section(ui, draft, capture, pipeline);
    if !matches!(ptt_action, HotkeyAction::None) {
        ptt_action
    } else {
        paste_action
    }
}

fn push_to_talk_section(
    ui: &mut Ui,
    draft: &mut Settings,
    capture: &mut HotkeyCapture,
    pipeline: &mut PipelineController,
) -> HotkeyAction {
    subhead(ui, "Push-to-talk");

    if capture.recording_target() == Some(CaptureTarget::PushToTalk) {
        return recording_box(
            ui,
            capture,
            pipeline,
            "Let go of everything to set it. Hold a modifier with any key, or pick an F-key — Esc to cancel.",
            |chord| draft.hotkey.ptt_key = chord,
        );
    }

    let mut action = HotkeyAction::None;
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
                action = HotkeyAction::StartRequested(CaptureTarget::PushToTalk);
            }
        }
        if hark_hotkey::capture_supported()
            && ui
                .button(if typing { "Record" } else { "Change" })
                .on_hover_text("Press and hold the keys you want; Hark captures them")
                .clicked()
        {
            action = HotkeyAction::StartRequested(CaptureTarget::PushToTalk);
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
            Some(why) => {
                ui.label(
                    RichText::new(why.message())
                        .small()
                        .color(theme::warning(ui.visuals())),
                );
            }
            None => {
                ui.label(
                    RichText::new("Hold these keys together to dictate; release to inject.")
                        .small()
                        .weak(),
                );
                if let Some(known) = chord.known_shortcut() {
                    ui.label(
                        RichText::new(known.message())
                            .small()
                            .color(theme::warning(ui.visuals())),
                    );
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
    action
}

fn paste_last_section(
    ui: &mut Ui,
    draft: &mut Settings,
    capture: &mut HotkeyCapture,
    pipeline: &mut PipelineController,
) -> HotkeyAction {
    subhead(ui, "Paste last dictation");

    let auto_default = draft.hotkey.default_paste_last_key();

    if capture.recording_target() == Some(CaptureTarget::PasteLast) {
        return recording_box(
            ui,
            capture,
            pipeline,
            "Let go of everything to set it. Push-to-talk + V works here — Esc to cancel.",
            |chord| {
                // Keep linked to push-to-talk + V when the user records the default.
                if auto_default.as_deref() == Some(chord.as_str()) {
                    draft.hotkey.paste_last_key = None;
                } else {
                    draft.hotkey.paste_last_key = Some(chord);
                }
            },
        );
    }

    let mut action = HotkeyAction::None;
    let typing = capture.typing(CaptureTarget::PasteLast);
    let effective = draft.hotkey.effective_paste_last_key();

    ui.horizontal(|ui| {
        if typing {
            let mut text = match &draft.hotkey.paste_last_key {
                Some(s) => s.clone(),
                None => auto_default.clone().unwrap_or_default(),
            };
            let hint = auto_default
                .as_deref()
                .unwrap_or("Unassigned, e.g. LCtrl+LWin+V");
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
            }
        } else {
            let (label, empty) = match &effective {
                Some(raw) => (hark_hotkey::pretty_chord(raw), false),
                None => ("Unassigned".to_string(), true),
            };
            if chord_display(ui, &label, empty).clicked() {
                action = HotkeyAction::StartRequested(CaptureTarget::PasteLast);
            }
        }

        if hark_hotkey::capture_supported()
            && ui
                .button(if typing { "Record" } else { "Change" })
                .on_hover_text("Press and hold the keys you want; Hark captures them")
                .clicked()
        {
            action = HotkeyAction::StartRequested(CaptureTarget::PasteLast);
        }

        if effective.is_some()
            && ui
                .button("Clear")
                .on_hover_text("Disable the paste-last shortcut")
                .clicked()
        {
            draft.hotkey.paste_last_key = Some(String::new());
        }

        if draft.hotkey.paste_last_key.is_some() {
            let hover = match &auto_default {
                Some(def) => format!(
                    "Back to {} (push-to-talk + V)",
                    hark_hotkey::pretty_chord(def)
                ),
                None => "Follow push-to-talk + V".to_string(),
            };
            if ui.button("Reset").on_hover_text(hover).clicked() {
                draft.hotkey.paste_last_key = None;
            }
        }
    });

    if let Some(notice) = capture.notice_for(CaptureTarget::PasteLast) {
        inline_error(ui, notice);
    }

    if let Err(err) = draft.validate_paste_last_shortcut() {
        inline_error(ui, &err.to_string());
    } else if let Some(raw) = &effective {
        match hark_hotkey::PttChord::parse(raw) {
            Ok(chord) => match chord.paste_last_rejection() {
                Some(why) => {
                    ui.label(
                        RichText::new(why.message())
                            .small()
                            .color(theme::warning(ui.visuals())),
                    );
                }
                None => {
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
                        ui.label(
                            RichText::new(known.message())
                                .small()
                                .color(theme::warning(ui.visuals())),
                        );
                    }
                }
            },
            Err(e) => inline_error(ui, &e.to_string()),
        }
    } else {
        let desc = if draft.hotkey.paste_last_key.is_some() {
            "Unassigned. Click Change to set a shortcut, or Reset to follow push-to-talk + V."
        } else {
            "Push-to-talk + V isn't available for this chord; click Change to set a custom shortcut."
        };
        ui.label(RichText::new(desc).small().weak());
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
fn recording_box(
    ui: &mut Ui,
    capture: &mut HotkeyCapture,
    pipeline: &mut PipelineController,
    hint: &str,
    apply: impl FnOnce(String),
) -> HotkeyAction {
    let mut action = capture.poll_with(pipeline, apply);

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
                ui.label(
                    RichText::new(known.message())
                        .small()
                        .color(theme::warning(ui.visuals())),
                );
            }
            if let Some(rejected) = capture.rejected() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(rejected.message())
                        .small()
                        .color(theme::warning(ui.visuals())),
                );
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
    if (ui.button("Cancel").clicked() || escaped) && !matches!(action, HotkeyAction::Ended) {
        action = capture.cancel(pipeline);
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(250));
    action
}

/// The current chord rendered as a clickable field. Looks like the read-only
/// value it is, but senses clicks so the whole control is the record affordance.
fn chord_display(ui: &mut Ui, shortcut: &str, weak: bool) -> egui::Response {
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
