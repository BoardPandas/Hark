//! Shared widgets: the confirmation modal (spec §3.11) and the
//! centered empty/error state every panel ships (state coverage rule: a
//! blank region is a bug). Destructive actions never fire on first click;
//! the confirm button carries the verb, and Cancel is the focused default.

use crate::theme;
use egui::{Id, Key, Modal, RichText, Ui};

pub fn caption(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text).small().weak());
}

pub fn small_warning(ui: &mut Ui, text: impl Into<String>) {
    ui.label(
        RichText::new(text)
            .small()
            .color(theme::warning(ui.visuals())),
    );
}

pub fn inline_error(ui: &mut Ui, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(theme::icon_text(theme::icons::WARNING).color(theme::danger(ui.visuals())));
        ui.label(RichText::new(text).small());
    });
}

pub fn icon_button(ui: &mut Ui, glyph: &str, label: &str) -> egui::Response {
    let response = ui.button(theme::icon_label_job(ui.style(), glyph, label));
    theme::focus_ring(ui, &response);
    response
}

/// Centered panel state: icon, one-line title, weak caption. Serves empty,
/// gated, and error states alike (the icon and copy carry the difference).
pub fn empty_state(ui: &mut Ui, icon: &str, title: &str, caption: &str) {
    ui.add_space(theme::EMPTY_GAP);
    ui.vertical_centered(|ui| {
        ui.label(
            theme::icon_text(icon)
                .size(theme::EMPTY_ICON_SIZE)
                .color(ui.visuals().weak_text_color()),
        );
        ui.add_space(6.0);
        ui.label(RichText::new(title).text_style(theme::subheading()));
        ui.label(RichText::new(caption).weak());
    });
}

enum ConfirmKind {
    Destructive,
    Transcribe,
    ReplaceTranscript,
}

/// A pending confirmation. Callers hold at most one in state
/// and render it every frame until it resolves.
pub struct Confirm {
    kind: ConfirmKind,
    title: String,
    body: String,
    /// The action verb ("Remove key", "Transcribe recording").
    action: String,
    /// Focus lands on Cancel the first frame (safe default under Enter).
    focus_cancel: bool,
}

impl Confirm {
    pub fn new(
        title: impl Into<String>,
        body: impl Into<String>,
        action: impl Into<String>,
    ) -> Self {
        Confirm {
            kind: ConfirmKind::Destructive,
            title: title.into(),
            body: body.into(),
            action: action.into(),
            focus_cancel: true,
        }
    }

    /// Initial transcription uploads audio. Only a rerun risks replacing text.
    pub fn for_transcription(mut self, replaces_transcript: bool) -> Self {
        self.kind = if replaces_transcript {
            ConfirmKind::ReplaceTranscript
        } else {
            ConfirmKind::Transcribe
        };
        self
    }

    /// Only the replacement warning asks permission to overwrite saved text.
    pub fn replaces_transcript(&self) -> bool {
        matches!(self.kind, ConfirmKind::ReplaceTranscript)
    }

    /// Render the modal. `Some(true)` = confirmed, `Some(false)` = declined
    /// (Cancel, Esc, or backdrop click), `None` = still open.
    pub fn show(&mut self, ui: &Ui, id_salt: &str) -> Option<bool> {
        let mut outcome = None;
        let modal = Modal::new(Id::unique(("confirm", id_salt)))
            .frame(theme::dialog_frame(ui.visuals()))
            .show(ui.ctx(), |ui| {
                ui.set_max_width(theme::DIALOG_WIDTH);
                let visuals = ui.visuals();
                let (icon, color, button) = match self.kind {
                    ConfirmKind::Destructive => (
                        theme::icons::TRASH,
                        theme::danger(visuals),
                        theme::danger_button(visuals, &self.action),
                    ),
                    ConfirmKind::Transcribe => (
                        theme::icons::WAVEFORM,
                        theme::accent(visuals),
                        theme::primary_button(visuals, &self.action),
                    ),
                    ConfirmKind::ReplaceTranscript => (
                        theme::icons::WARNING,
                        theme::warning(visuals),
                        theme::danger_button(visuals, &self.action),
                    ),
                };
                ui.label(
                    theme::icon_text(icon)
                        .size(theme::DIALOG_TITLE_SIZE)
                        .color(color),
                );
                ui.add_space(theme::GAP);
                ui.label(
                    // The heading role: Inter Medium, or Cinzel Decorative
                    // under Wizard lettering.
                    RichText::new(&self.title)
                        .text_style(egui::TextStyle::Heading)
                        .size(theme::DIALOG_TITLE_SIZE),
                );
                ui.add_space(2.0);
                ui.label(RichText::new(&self.body).weak());
                ui.add_space(theme::SECTION_GAP);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(button).clicked() {
                        outcome = Some(true);
                    }
                    let cancel = ui.button("Cancel");
                    if self.focus_cancel {
                        cancel.request_focus();
                        self.focus_cancel = false;
                    }
                    if cancel.clicked() {
                        outcome = Some(false);
                    }
                });
                // Escape wins even if the destructive button fired in this frame.
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    outcome = Some(false);
                }
            });
        // A backdrop click also cancels.
        if outcome.is_none() && modal.should_close() {
            outcome = Some(false);
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmations_distinguish_upload_replacement_and_deletion() {
        let confirm = || Confirm::new("Continue?", "Details", "Continue");
        for (mut dialog, expected) in [
            (confirm().for_transcription(false), theme::icons::WAVEFORM),
            (confirm().for_transcription(true), theme::icons::WARNING),
            (confirm(), theme::icons::TRASH),
        ] {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let mut frame = || {
                ctx.run_ui(Default::default(), |ui| {
                    assert_eq!(dialog.show(ui, "test"), None);
                })
            };
            frame().drop_without_applying_deltas();
            let output = frame();
            let visible = output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == expected));
            output.drop_without_applying_deltas();
            assert!(visible);
        }
    }
}
