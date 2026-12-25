//! The Invocations page: trigger phrase -> canned text, listed and edited.
//!
//! Say a phrase, get a block of text you wrote, injected byte for byte.
//! Every change persists immediately and restarts the pipeline (the trigger
//! matcher is built at pipeline start); the caller owns persistence.
//!
//! The editor and its alternate-phrase widget live in sibling modules.

mod aliases;
mod book;
mod editor;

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

    /// Render. Returns true when `invocations` changed (caller persists).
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
                            if let Some(reason) = skip_reason(&invocations.entries, index) {
                                reason_line(ui, theme::warning(ui.visuals()), &reason);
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

/// Why the entry at `index` cannot fully arm, or `None` when its primary
/// trigger and every alternate are usable.
///
/// Mirrors `hark_spellbook::Expander::new`'s build-time gate, using the
/// spellbook's own tokenizer so the two can never disagree about what
/// counts as a word (hyphens split: "access-granted" is two words).
fn skip_reason(entries: &[Invocation], index: usize) -> Option<String> {
    let mut seen = Vec::new();
    for (row_index, entry) in entries.iter().enumerate().take(index + 1) {
        if hark_spellbook::phrase_word_count(&entry.phrase) < hark_spellbook::MIN_TRIGGER_WORDS {
            if row_index == index {
                return Some("Won't fire: a trigger needs at least two words.".to_string());
            }
            continue;
        }
        if entry.expansion.is_empty() {
            if row_index == index {
                return Some("Won't fire: this invocation has no text to type.".to_string());
            }
            continue;
        }

        let key = hark_spellbook::normalized_phrase(&entry.phrase);
        if seen.contains(&key) {
            if row_index == index {
                return Some(
                    "Won't fire: an earlier invocation already uses this trigger.".to_string(),
                );
            }
            continue;
        }
        seen.push(key);

        for alias in &entry.aliases {
            if hark_spellbook::phrase_word_count(alias) < hark_spellbook::MIN_TRIGGER_WORDS {
                if row_index == index {
                    return Some(
                        "An alternate won't fire: each one needs at least two words.".to_string(),
                    );
                }
                continue;
            }
            let key = hark_spellbook::normalized_phrase(alias);
            if seen.contains(&key) {
                if row_index == index {
                    return Some(
                        "An alternate won't fire: an earlier trigger or alternate already uses it."
                            .to_string(),
                    );
                }
                continue;
            }
            seen.push(key);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use hark_config::Scope;

    fn entries(rows: &[(&str, &str)]) -> Vec<Invocation> {
        rows.iter()
            .map(|(phrase, expansion)| Invocation {
                phrase: phrase.to_string(),
                aliases: Vec::new(),
                expansion: expansion.to_string(),
                scope: Scope::Utterance,
            })
            .collect()
    }

    #[test]
    fn skip_reason_names_each_way_an_entry_can_be_dead() {
        let one_word = entries(&[("granted", "text")]);
        assert!(skip_reason(&one_word, 0).unwrap().contains("two words"));

        let empty = entries(&[("access granted", "")]);
        assert!(skip_reason(&empty, 0).unwrap().contains("no text"));

        // Hyphens split, so this clears the two-word gate like the expander.
        let hyphen = entries(&[("access-granted", "text")]);
        assert_eq!(skip_reason(&hyphen, 0), None);
    }

    #[test]
    fn only_the_later_duplicate_is_flagged() {
        // First wins in the expander, so the first row is the live one and
        // must not be marked dead.
        let rows = entries(&[("access granted", "first"), ("Access-Granted!", "second")]);
        assert_eq!(skip_reason(&rows, 0), None);
        assert!(skip_reason(&rows, 1).unwrap().contains("already uses"));
    }

    #[test]
    fn an_earlier_alternate_shadows_a_later_primary_trigger() {
        let mut rows = entries(&[("commit and", "first"), ("come in and", "second")]);
        rows[0].aliases.push("come in and".to_string());

        assert_eq!(skip_reason(&rows, 0), None);
        assert!(skip_reason(&rows, 1).unwrap().contains("already uses"));
    }

    #[test]
    fn a_bad_alternate_warns_without_calling_the_invocation_dead() {
        let mut rows = entries(&[("commit and", "text")]);
        rows[0].aliases.push("and".to_string());

        let warning = skip_reason(&rows, 0).expect("the bad alternate is visible");
        assert!(warning.contains("alternate"));
        assert!(warning.contains("two words"));
    }
}
