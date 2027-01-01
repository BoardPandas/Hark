//! The shortcut that edits the selected text by voice. Off until the user sets
//! one, because each edit sends the selection to the text provider, so the
//! section says where the text goes before there is a shortcut to press.

use super::capture::{CaptureTarget, HotkeyCapture};
use super::cleanup::text_provider_name;
use super::form::subhead;
use super::hotkey::{chord_display, recording_box};
use crate::pipeline::PipelineController;
use crate::ui::widgets::{inline_error, small_warning};
use egui::{RichText, TextEdit, Ui};
use hark_config::Settings;

const TARGET: CaptureTarget = CaptureTarget::EditSelection;

pub(super) fn section(
    ui: &mut Ui,
    draft: &mut Settings,
    capture: &mut HotkeyCapture,
    pipeline: &mut PipelineController,
) -> Option<CaptureTarget> {
    subhead(ui, "Edit selected text");

    if capture.recording_target() == Some(TARGET) {
        recording_box(
            ui,
            capture,
            pipeline,
            "Let go of everything to set it. Use an F-key, or modifier keys held together. Esc to cancel.",
            |chord| draft.hotkey.edit_key = Some(chord),
        );
        return None;
    }

    let mut action = None;
    let typing = capture.typing(TARGET);
    ui.horizontal(|ui| {
        if typing {
            let mut text = draft.hotkey.edit_key.clone().unwrap_or_default();
            let field = TextEdit::singleline(&mut text)
                .id_salt("edit-key-input")
                .hint_text("Off, e.g. LCtrl+F9")
                .desired_width(160.0);
            if ui.add(field).changed() {
                draft.hotkey.edit_key = (!text.trim().is_empty()).then_some(text);
            }
        } else {
            let set = draft.hotkey.effective_edit_key();
            let label = set.map_or("Off".to_string(), hark_hotkey::pretty_chord);
            if chord_display(ui, &label, set.is_none()).clicked() {
                action = Some(TARGET);
            }
        }
        if hark_hotkey::capture_supported()
            && ui
                .button(if typing { "Record" } else { "Change" })
                .on_hover_text("Press and hold the keys you want; Hark captures them")
                .clicked()
        {
            action = Some(TARGET);
        }
        if draft.hotkey.effective_edit_key().is_some()
            && ui
                .button("Clear")
                .on_hover_text("Turn editing by voice off")
                .clicked()
        {
            draft.hotkey.edit_key = None;
        }
    });

    if let Some(notice) = capture.notice_for(TARGET) {
        inline_error(ui, notice);
    }
    let on = match draft.effective_edit_chord() {
        Err(e) => {
            inline_error(ui, &e.to_string());
            true
        }
        Ok(None) => false,
        Ok(Some(chord)) => {
            if let Some(known) = chord.known_shortcut() {
                small_warning(ui, known.message());
            }
            true
        }
    };
    let provider = text_provider_name(draft);
    ui.label(
        RichText::new(format!(
            "Select text in any app, hold the shortcut, and say what to change, like \u{201c}make \
             this shorter\u{201d}. Let go and the new text replaces it. Each edit sends the \
             selected text and what you said to {}. History keeps neither.",
            provider.unwrap_or("your cleanup provider"),
        ))
        .small()
        .weak(),
    );
    if on && provider.is_none() {
        small_warning(
            ui,
            "Editing needs a text provider. Set one up in Dictation, under Cleanup provider.",
        );
    }

    if hark_hotkey::capture_supported() {
        let link = if typing {
            "Record it instead"
        } else {
            "Type it instead"
        };
        if ui.link(RichText::new(link).small()).clicked() {
            capture.toggle_typing(TARGET);
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(draft: &mut Settings) -> String {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut capture = HotkeyCapture::default();
        let mut pipeline = PipelineController::with_last_text(None, None);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let _ = section(ui, draft, &mut capture, &mut pipeline);
        });
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(t) => Some(format!("{}\n", t.galley.text())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn it_is_off_by_default_and_names_where_the_text_goes() {
        let mut draft = Settings::from_toml("[provider]\nkind='openai'").unwrap();
        let text = texts(&mut draft);
        assert!(text.contains("what you said to OpenAI."), "{text}");
        assert!(!text.contains("Clear"), "{text}");
        assert_eq!(
            draft.hotkey.edit_key, None,
            "drawing the section changes nothing"
        );
    }

    #[test]
    fn a_set_shortcut_warns_about_a_missing_provider_and_a_conflict() {
        // Deepgram has no chat endpoint, so there is nothing to inherit.
        let mut draft =
            Settings::from_toml("[provider]\nkind='deepgram'\n[hotkey]\nedit_key='LCtrl+F9'")
                .unwrap();
        let text = texts(&mut draft);
        assert!(text.contains("needs a text provider"), "{text}");
        assert!(text.contains("Clear"), "{text}");
        assert!(!text.contains("conflicts"), "{text}");

        // Changing push-to-talk afterwards is the user's easiest way into one.
        draft.hotkey.ptt_key = "F9".into();
        let text = texts(&mut draft);
        assert!(text.contains("conflicts with push-to-talk"), "{text}");
    }
}
