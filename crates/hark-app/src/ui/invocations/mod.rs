//! The Invocations page: trigger phrase -> canned text, listed and edited.
//!
//! Say a phrase, get a block of text you wrote, injected byte for byte.
//! The caller saves edits immediately. The trigger matcher updates when the
//! pipeline is idle and no held dictation needs a retry.
//!
//! The editor and its alternate-phrase widget live in sibling modules.

mod aliases;
mod book;
mod editor;
mod skip;

use crate::theme;
use crate::ui::book::{Book, BookView};
use crate::ui::widgets;
use editor::{Draft, Outcome};
use egui::{Id, Label, RichText, Sense, Ui};
use hark_config::{Invocation, Invocations};

fn view_id() -> Id {
    Id::unique("hark-invocations-view-v1")
}

/// One-line preview length for the expansion column.
const PREVIEW_CHARS: usize = 80;

pub struct InvocationsPage {
    /// The open editor: a new entry, or an existing row by index. At most
    /// one at a time.
    draft: Option<Draft>,
    /// Persistence failure surfaced by the caller; sticky until it clears.
    notice: Option<String>,
    /// The book view's position. The view choice itself is persisted.
    book: Book,
}

impl InvocationsPage {
    pub fn new() -> Self {
        InvocationsPage {
            draft: None,
            notice: None,
            book: Book::default(),
        }
    }

    pub fn set_notice(&mut self, notice: Option<String>) {
        self.notice = notice;
    }

    pub(crate) fn has_unsaved_edits(&self, saved: &Invocations) -> bool {
        self.notice.is_some()
            || self
                .draft
                .as_ref()
                .is_some_and(|draft| draft.has_unsaved_edits(&saved.entries))
    }

    /// Returns true on a change or an explicit retry of a failed save.
    pub fn show(&mut self, ui: &mut Ui, invocations: &mut Invocations) -> bool {
        // In the list, an open editor owns the whole page: a full-screen form
        // is easier to reason about than an inline one that reflows the list
        // under the cursor while a multi-line expansion grows. The book lays
        // itself flat for the same reason (`book_view`).
        if let Some(draft) = &mut self.draft {
            if crate::ui::book::view(ui.ctx(), view_id()) == BookView::List {
                let outcome = draft.show(ui, &invocations.entries);
                return self.apply_outcome(&mut invocations.entries, outcome);
            }
        }

        ui.label(
            RichText::new(
                "Say the trigger phrase and Hark types the text you wrote, exactly as \
                 you wrote it. Canned text never goes through a cleanup voice, so it \
                 cannot be reworded on the way to your cursor.",
            )
            .weak(),
        );
        ui.add_space(8.0);

        let mut view = BookView::List;
        ui.horizontal(|ui| {
            // Disabled while a draft is open in the book: a second click
            // would throw away what is being written.
            let new = ui.add_enabled(
                self.draft.is_none(),
                theme::primary_button(
                    ui.visuals(),
                    theme::icon_label_job(ui.style(), theme::icons::LIGHTNING, "New invocation"),
                ),
            );
            if new.clicked() {
                self.draft = Some(Draft::new_entry());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                view = crate::ui::book::view_toggle(ui, view_id());
            });
        });

        if let Some(error) = &self.notice {
            ui.add_space(6.0);
            widgets::inline_error(ui, error);
            if ui.button("Retry saving").clicked() {
                return true;
            }
        }
        ui.add_space(8.0);

        if view == BookView::Book {
            return self.book_view(ui, invocations);
        }
        if self.draft.is_some() {
            // "New invocation" clicked this frame: the editor takes the page
            // from the next one.
            return false;
        }
        if invocations.entries.is_empty() {
            empty_state(ui);
            return false;
        }
        self.list(ui, invocations)
    }

    /// The row list. Plain `ScrollArea::show`, never `show_rows`: rows are
    /// non-uniform (a warning line appears only on entries that cannot
    /// fire), and LL-G `rust/egui-show-rows-uniform-height` is exactly that
    /// -- `row_height * count` arithmetic desyncs the scrollbar and shifts
    /// rows under the cursor.
    fn list(&mut self, ui: &mut Ui, invocations: &mut Invocations) -> bool {
        let mut delete: Option<usize> = None;
        let mut edit: Option<usize> = None;
        let reasons = skip::skip_reasons(&invocations.entries);

        egui::ScrollArea::vertical()
            .id_salt("invocations-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, entry) in invocations.entries.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - 96.0).max(160.0));
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    theme::icon_text(theme::icons::LIGHTNING)
                                        .color(theme::hue(ui.visuals(), theme::Hue::Rose)),
                                );
                                ui.label(
                                    RichText::new(&entry.phrase).text_style(theme::subheading()),
                                );
                                theme::chip(ui, theme::Hue::Rose, None, entry.scope.label());
                                match entry.aliases.len() {
                                    0 => {}
                                    1 => {
                                        ui.label(RichText::new("1 alternate").small().weak());
                                    }
                                    count => {
                                        ui.label(
                                            RichText::new(format!("{count} alternates"))
                                                .small()
                                                .weak(),
                                        );
                                    }
                                }
                            });
                            let text = crate::ui::format::preview(&entry.expansion, PREVIEW_CHARS);
                            let preview = Label::new(RichText::new(text).small().weak())
                                .sense(Sense::click());
                            if ui.add(preview).on_hover_text("Click to edit").clicked() {
                                edit = Some(index);
                            }
                            // A hand-edited config can hold entries that
                            // will never arm. Say so on the row rather than
                            // letting the user wonder why nothing happens.
                            if let Some(reason) = reasons[index] {
                                reason_line(ui, theme::warning(ui.visuals()), reason);
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            if ui
                                .button(theme::icon_text(theme::icons::TRASH))
                                .on_hover_text("Delete invocation")
                                .clicked()
                            {
                                delete = Some(index);
                            }
                            if ui.button("Edit").clicked() {
                                edit = Some(index);
                            }
                        });
                    });
                    theme::fading_rule(ui, theme::ROW_GAP);
                }
            });

        if let Some(index) = edit {
            self.draft = Some(Draft::existing(index, &invocations.entries[index]));
        }
        if let Some(index) = delete {
            self.delete(&mut invocations.entries, index);
        }
        delete.is_some()
    }

    fn delete(&mut self, entries: &mut Vec<Invocation>, index: usize) {
        if index < entries.len() {
            entries.remove(index);
        }
        self.draft = None;
    }

    /// What the editor's Save, Cancel and Delete do, in both views. Returns
    /// true when `entries` changed. Afterwards the book opens on the saved
    /// entry (or where the deleted one was).
    fn apply_outcome(&mut self, entries: &mut Vec<Invocation>, outcome: Outcome) -> bool {
        match outcome {
            Outcome::Open => false,
            Outcome::Cancelled => {
                self.draft = None;
                false
            }
            Outcome::Saved(entry, index) => {
                self.book.anchor = match index {
                    Some(i) if i < entries.len() => {
                        entries[i] = entry;
                        i
                    }
                    // A stale index would be a bug. Append to preserve the user's text.
                    _ => {
                        entries.push(entry);
                        entries.len() - 1
                    }
                };
                self.draft = None;
                true
            }
            Outcome::Deleted(index) => {
                self.delete(entries, index);
                self.book.anchor = crate::ui::book::clamp_anchor(index, entries.len());
                true
            }
        }
    }
}

/// The "you say -> Hark types" example, so the value is obvious before the
/// user has typed anything.
fn empty_state(ui: &mut Ui) {
    widgets::empty_state(
        ui,
        theme::icons::LIGHTNING,
        "No invocations yet.",
        "Pair a phrase you say with a block of text you'd rather not retype.",
    );
    ui.add_space(14.0);
    ui.vertical_centered(|ui| {
        egui::Grid::new("invocations-example")
            .num_columns(2)
            .spacing([18.0, 4.0])
            .show(ui, |ui| {
                ui.label(RichText::new("You say").small().weak());
                ui.label(RichText::new("Hark types").small().weak());
                ui.end_row();
                ui.label(RichText::new("\"access granted\"").monospace());
                ui.label(
                    RichText::new("You have access to the Support Forge tools\u{2026}").weak(),
                );
                ui.end_row();
            });
    });
}

fn reason_line(ui: &mut Ui, color: egui::Color32, reason: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(theme::icon_text(theme::icons::WARNING).small().color(color));
        ui.label(RichText::new(reason).small().color(color));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use hark_config::Scope;

    /// Both views work the warnings out once per frame: each phrase is
    /// tokenized once, however many rows ask. Row-by-row asking was cubic.
    #[test]
    fn a_frame_tokenizes_each_phrase_once_in_both_views() {
        let mut invocations = Invocations {
            entries: (0..40)
                .map(|i| Invocation {
                    phrase: format!("insert paragraph {i}"),
                    aliases: vec![format!("in cert paragraph {i}")],
                    expansion: "text".to_string(),
                    scope: Scope::Utterance,
                })
                .collect(),
        };
        for view in ["list", "book"] {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            ctx.data_mut(|d| d.insert_persisted(view_id(), view.to_owned()));
            let mut page = InvocationsPage::new();
            let mut passes = 0;
            skip::tests::NORMALIZED.set(0);
            for _ in 0..2 {
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    passes += 1;
                    page.show(ui, &mut invocations);
                });
                output.textures_delta.clear();
            }
            assert_eq!(skip::tests::NORMALIZED.get(), passes * 80, "{view}");
        }
    }
}
