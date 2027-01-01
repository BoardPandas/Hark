//! Settings → Privacy: save a copy of the storage key, or enter one when the
//! history on this computer is locked.

use super::form::subhead;
use crate::storage::access::{self, KEYCHAIN};
use crate::theme;
use egui::{RichText, TextEdit, Ui};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use zeroize::Zeroize;

type Outcome = Result<String, String>;

#[derive(Default)]
pub(super) struct RecoveryKey {
    paste: String,
    notice: Option<Outcome>,
    /// A save dialog is open on its own thread: on this one it would freeze
    /// the event loop, the recording pill included.
    saving: Option<Receiver<Option<Outcome>>>,
    unlock_requested: bool,
}

impl RecoveryKey {
    pub(super) fn poll(&mut self) {
        let Some(rx) = &self.saving else { return };
        match rx.try_recv() {
            Ok(outcome) => {
                if outcome.is_some() {
                    self.notice = outcome;
                }
                self.saving = None;
            }
            Err(TryRecvError::Disconnected) => {
                self.notice = Some(Err("Could not save the recovery key.".into()));
                self.saving = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    pub(super) fn take_unlock_request(&mut self) -> bool {
        std::mem::take(&mut self.unlock_requested)
    }

    /// The app tried to open storage with the restored key.
    pub(super) fn unlocked(&mut self, error: Option<&str>) {
        self.notice = Some(match error {
            None => Ok("Unlocked. Your history and meetings are back.".into()),
            Some(e) => Err(e.to_string()),
        });
    }

    pub(super) fn show(&mut self, ui: &mut Ui, storage_open: bool) {
        if storage_open {
            self.save_row(ui);
        } else {
            self.restore_row(ui);
        }
        match &self.notice {
            Some(Ok(text)) => {
                ui.horizontal_wrapped(|ui| {
                    let ink = theme::success(ui.visuals());
                    ui.label(theme::icon_text(theme::icons::CHECK).color(ink));
                    ui.label(RichText::new(text).small());
                });
            }
            Some(Err(text)) => crate::ui::widgets::inline_error(ui, text),
            None => {}
        }
    }

    fn save_row(&mut self, ui: &mut Ui) {
        subhead(ui, "Recovery key");
        ui.label(
            RichText::new(format!(
                "Your history, meetings and recordings are encrypted with a key kept only in \
                 {KEYCHAIN}. If this computer is reset or replaced, a copy of that key is the \
                 only way to read them. Anyone with the key and your Hark data can read them \
                 too, so keep it somewhere private, such as a password manager."
            ))
            .small()
            .weak(),
        );
        let save = egui::Button::new("Save recovery key…");
        if ui.add_enabled(self.saving.is_none(), save).clicked() {
            self.notice = None;
            self.start_save(ui.ctx());
        }
    }

    fn start_save(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("hark-recovery-key".into())
            .spawn(move || {
                let name = "Hark recovery key.txt";
                let outcome = crate::ui::meetings::ask_path(name, "Text file", "txt").map(|path| {
                    access::save_recovery_key(&path)
                        .map(|()| format!("Recovery key saved to {}.", path.display()))
                });
                let _ = tx.send(outcome);
                crate::app::wake_ui(&ctx);
            });
        match spawned {
            Ok(_) => self.saving = Some(rx),
            Err(e) => self.notice = Some(Err(format!("Could not save the recovery key: {e}"))),
        }
    }

    fn restore_row(&mut self, ui: &mut Ui) {
        subhead(ui, "Unlock your history");
        ui.label(
            RichText::new(
                "Hark could not open its saved history. If History says it is locked, paste the \
                 recovery key you saved.",
            )
            .small()
            .weak(),
        );
        ui.horizontal_wrapped(|ui| {
            let mut field = TextEdit::singleline(&mut self.paste)
                .password(true)
                .hint_text("Paste recovery key")
                .desired_width(280.0)
                .show(ui);
            // Masking alone leaves the plaintext in egui's undo history.
            field.state.clear_undoer();
            let response = field.response.response;
            let entered = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let filled = !self.paste.trim().is_empty();
            let clicked = ui
                .add_enabled(filled, egui::Button::new("Unlock"))
                .clicked();
            if filled && (clicked || entered) {
                match access::restore_recovery_key(&self.paste) {
                    Ok(()) => self.unlock_requested = true,
                    Err(e) => self.notice = Some(Err(e)),
                }
                self.paste.zeroize();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(section: &mut RecoveryKey, open: bool) -> Vec<String> {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut frame = ctx.run_ui(Default::default(), |ui| section.show(ui, open));
        frame.textures_delta.clear();
        frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn open_storage_offers_a_copy_and_locked_storage_offers_the_way_back() {
        let mut section = RecoveryKey::default();
        let open = labels(&mut section, true);
        assert!(open.iter().any(|t| t == "Save recovery key…"), "{open:?}");
        assert!(!open.iter().any(|t| t == "Unlock"), "{open:?}");
        let locked = labels(&mut section, false);
        assert!(locked.iter().any(|t| t == "Unlock"), "{locked:?}");
        assert!(!locked.iter().any(|t| t == "Save recovery key…"));
    }

    #[test]
    fn a_cancelled_dialog_says_nothing_and_a_dead_worker_says_it_failed() {
        let mut section = RecoveryKey::default();
        let (tx, rx) = mpsc::channel();
        section.saving = Some(rx);
        section.poll();
        assert!(section.saving.is_some(), "still open");
        tx.send(None).unwrap();
        section.poll();
        assert!(section.saving.is_none() && section.notice.is_none());

        let (tx, rx) = mpsc::channel();
        section.saving = Some(rx);
        drop(tx);
        section.poll();
        assert!(section.saving.is_none());
        assert!(matches!(section.notice, Some(Err(_))));
    }

    #[test]
    fn the_unlock_request_is_handed_over_once_and_its_result_is_shown() {
        let mut section = RecoveryKey {
            unlock_requested: true,
            ..Default::default()
        };
        assert!(section.take_unlock_request());
        assert!(!section.take_unlock_request());
        section.unlocked(Some("still locked"));
        assert!(labels(&mut section, false)
            .iter()
            .any(|t| t.contains("still locked")));
        section.unlocked(None);
        assert!(labels(&mut section, true)
            .iter()
            .any(|t| t.contains("Unlocked.")));
    }
}
