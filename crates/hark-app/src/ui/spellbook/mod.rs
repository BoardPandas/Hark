//! The spellbook editor (spec §3.11): pinned add row (Enter adds), inline
//! term edit, per-entry alias list, per-row delete. Every change persists
//! immediately. The caller refreshes the pipeline once dictation and any
//! pending audio recovery finish, since entries are baked in at start.
//!
//! Two ways an entry corrects a transcript, and the difference is the whole
//! reason aliases exist:
//!
//! - the **term** is matched phonetically, so it catches spellings nobody
//!   enumerated;
//! - an **alias** is matched exactly, for the pairs the phonetic pass cannot
//!   or should not reach.
//!
//! Aliases live behind a per-entry Advanced affordance. Per-entry, never
//! global: a global mode would tax the simple path forever, and the common
//! case is still a bare word.

mod book;
mod check;
mod edit;
mod state;
mod suggested;

use crate::theme;
use crate::ui::book::{Book, BookView};
use crate::ui::{format, widgets};
use edit::{add_alias, is_common_word, Added};
use egui::text::{CCursor, CCursorRange};
use egui::{Id, Key, RichText, TextEdit, Ui};
use hark_config::SpellbookEntry;

fn view_id() -> Id {
    Id::unique("hark-spellbook-view-v1")
}

struct AliasEditor {
    row: usize,
    draft: String,
    open: bool,
    widget: Option<Id>,
}

#[derive(Default)]
pub struct SpellbookPage {
    add: String,
    /// Misheard spelling to store alongside the term being added. Filled by a
    /// History handoff; typed by hand only in advanced mode.
    add_alias: String,
    add_advanced: bool,
    /// In-progress row edit: (index, buffer). At most one at a time.
    edit: Option<(usize, String)>,
    edit_needs_focus: bool,
    /// A new term can close the editor without discarding the row's draft.
    aliases: Option<AliasEditor>,
    /// Persistence failure surfaced by the caller; sticky until it clears.
    notice: Option<String>,
    /// The transcript span the add row was primed from, when the user arrived
    /// by selecting text in History.
    primed_from: Option<String>,
    add_needs_focus: bool,
    /// Last add this session, offered for one-click undo here and on History.
    last_added: Option<Added>,
    /// The user finished (saved or cancelled) a History handoff, so the caller
    /// should take them back to the entry they were reading.
    return_to_history: bool,
    /// The book view's position. The view choice itself is persisted.
    book: Book,
    suggested: suggested::Suggested,
}

impl SpellbookPage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_notice(&mut self, notice: Option<String>) {
        self.notice = notice;
    }

    pub(crate) fn has_unsaved_edits(&self, entries: &[SpellbookEntry]) -> bool {
        self.notice.is_some()
            || !self.add.trim().is_empty()
            || (!self.add_alias.trim().is_empty()
                && self.primed_from.as_deref() != Some(self.add_alias.as_str()))
            || self.edit.as_ref().is_some_and(|(row, text)| {
                entries.get(*row).is_none_or(|entry| text != &entry.term)
            })
            || self
                .aliases
                .as_ref()
                .is_some_and(|editor| !editor.draft.trim().is_empty())
    }

    /// Arrive from a History selection: the misheard span becomes an **alias**
    /// and the term field waits for the correct spelling.
    ///
    /// Hark recognizes the alias and injects the term the user supplies.
    pub fn prime_add(&mut self, heard: String) {
        self.add.clear();
        self.add_alias = heard.clone();
        self.add_advanced = true;
        self.primed_from = Some(heard);
        self.add_needs_focus = true;
        self.last_added = None;
    }

    /// The term of the add that can still be undone, for History's notice.
    pub fn last_added(&self) -> Option<&str> {
        self.last_added.as_ref().map(|a| a.term.as_str())
    }

    pub fn dismiss_added(&mut self) {
        self.last_added = None;
    }

    /// True once, after a History handoff was saved or cancelled. The caller
    /// holds off acting on it until the save has been written: a failed save
    /// must leave the user on the page that shows why.
    pub fn take_return_to_history(&mut self) -> bool {
        std::mem::take(&mut self.return_to_history)
    }

    /// Returns true on a change or an explicit retry of a failed save.
    pub fn show(&mut self, ui: &mut Ui, entries: &mut Vec<SpellbookEntry>) -> bool {
        let mut changed = false;

        ui.label(
            RichText::new(
                "Corrections apply on this device after transcription; terms are \
                 also sent to your STT provider as accuracy hints.",
            )
            .weak(),
        );
        ui.add_space(6.0);

        changed |= self.add_row(ui, entries);
        changed |= self.undo_row(ui, entries);

        if let Some(error) = &self.notice {
            widgets::inline_error(ui, error);
            changed |= ui.button("Retry saving").clicked();
        }
        ui.add_space(8.0);

        let mut view = BookView::List;
        ui.horizontal(|ui| {
            ui.label(RichText::new("YOUR VOCABULARY").small().weak());
            if !entries.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "{} · saved automatically",
                        format::plural(entries.len() as u64, "term")
                    ))
                    .small()
                    .weak(),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                view = crate::ui::book::view_toggle(ui, view_id());
            });
        });
        if view == BookView::Book {
            return changed | self.book_view(ui, entries);
        }
        if entries.is_empty() {
            widgets::empty_state(
                ui,
                theme::icons::BOOK_OPEN,
                "Make yourself understood.",
                "Add names and terms your provider keeps missing.",
            );
            return changed;
        }
        changed | theme::card(ui, |ui| self.entry_list(ui, entries)).inner
    }

    /// The term editor both views share: commits on Enter or lost focus,
    /// Esc cancels. Returns true when `entries` changed.
    fn edit_term(&mut self, ui: &mut Ui, entries: &mut [SpellbookEntry], width: f32) -> bool {
        let Some((_, buffer)) = &mut self.edit else {
            return false;
        };
        // Reflowing the book or switching views must not change the focused
        // widget's identity. Start each edit with its own text undo history.
        let id = Id::unique("spellbook-term-edit");
        if self.edit_needs_focus {
            TextEdit::store_state(ui.ctx(), id, Default::default());
        }
        let response = ui.add(TextEdit::singleline(buffer).id(id).desired_width(width));
        if self.edit_needs_focus {
            response.request_focus();
            self.edit_needs_focus = false;
        }
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            self.edit = None;
        } else if response.lost_focus() {
            return self.finish_edit(entries);
        }
        false
    }

    /// The pinned add row, plus the Advanced alias field and its guard.
    fn add_row(&mut self, ui: &mut Ui, entries: &mut Vec<SpellbookEntry>) -> bool {
        let mut changed = false;

        // Arrived from a History selection: name what was heard, so the term
        // field reads as "type the correction" rather than "type something".
        if let Some(heard) = self.primed_from.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    theme::icon_text(theme::icons::LIGHTNING)
                        .small()
                        .color(theme::accent(ui.visuals())),
                );
                ui.label(
                    RichText::new(format!(
                        "Hark heard \u{201C}{heard}\u{201D}. Type the correct spelling. \
                         Keep Advanced checked to save the misheard version as an alias.",
                    ))
                    .small(),
                );
                // Back out without adding anything and land on the entry the
                // user was reading.
                if ui
                    .link(RichText::new("Cancel").small())
                    .on_hover_text("Back to History without adding anything")
                    .clicked()
                {
                    self.cancel_handoff();
                }
            });
            ui.add_space(2.0);
        }

        let mut submit = false;
        ui.horizontal(|ui| {
            let output = TextEdit::singleline(&mut self.add)
                .hint_text("Add a term")
                .desired_width(theme::TOOLBAR_SEARCH_WIDTH.min(ui.available_width() * 0.6))
                .show(ui);
            let response = output.response;
            if self.add_needs_focus {
                self.add_needs_focus = false;
                response.request_focus();
                let all =
                    CCursorRange::two(CCursor::new(0), CCursor::new(self.add.chars().count()));
                let mut state = output.state;
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), response.id);
            }
            if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                submit = true;
            }
            // TextEdit surrenders focus on Esc, so that frame is `lost_focus`.
            if self.primed_from.is_some()
                && response.lost_focus()
                && ui.input(|i| i.key_pressed(Key::Escape))
            {
                self.cancel_handoff();
            }
            if ui
                .add_enabled(
                    !self.add.trim().is_empty(),
                    theme::primary_button(ui.visuals(), "Add"),
                )
                .clicked()
            {
                submit = true;
            }
            ui.checkbox(&mut self.add_advanced, "Advanced")
                .on_hover_text("Also correct a specific misheard spelling to this term");
        });

        if self.add_advanced {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Also correct").small().weak());
                ui.add(
                    TextEdit::singleline(&mut self.add_alias)
                        .hint_text("what Hark heard")
                        .desired_width(240.0),
                );
            });
            alias_warning(ui, &self.add_alias);
        }

        if submit {
            changed = self.submit_add(entries);
        }
        changed
    }

    fn cancel_handoff(&mut self) {
        self.add.clear();
        self.add_alias.clear();
        self.primed_from = None;
        self.return_to_history = true;
    }

    /// One-click undo for the last add: a wrong term corrupts every later
    /// dictation containing that sound, so unmaking it must be cheaper than
    /// making it.
    fn undo_row(&mut self, ui: &mut Ui, entries: &mut Vec<SpellbookEntry>) -> bool {
        let Some(term) = self.last_added() else {
            return false;
        };
        let mut changed = false;
        if added_line(ui, term, false) == Some(AddedChoice::Undo) {
            changed = self.undo_last(entries);
        }
        ui.add_space(2.0);
        changed
    }

    /// The term rows scroll; the add row, the undo affirmation, and the notice
    /// above them stay pinned, as the toolbar does in History. Plain `show`,
    /// never `show_rows`: an open alias editor makes rows non-uniform, and
    /// LL-G `rust/egui-show-rows-uniform-height` is exactly that -- the
    /// `row_height * count` arithmetic desyncs the scrollbar and shifts rows
    /// under the cursor.
    fn entry_list(&mut self, ui: &mut Ui, entries: &mut Vec<SpellbookEntry>) -> bool {
        let mut changed = false;
        let mut delete: Option<usize> = None;
        egui::ScrollArea::vertical()
            .id_salt("spellbook-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for index in 0..entries.len() {
                    ui.horizontal(|ui| {
                        if self.edit.as_ref().is_some_and(|(i, _)| *i == index) {
                            let width = theme::TOOLBAR_SEARCH_WIDTH.min(ui.available_width() * 0.6);
                            changed |= self.edit_term(ui, entries, width);
                            return;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(&entries[index].term)
                                        .text_style(theme::subheading()),
                                )
                                .fill(egui::Color32::TRANSPARENT)
                                .stroke(egui::Stroke::NONE),
                            )
                            .on_hover_text("Click to edit")
                            .clicked()
                        {
                            changed |= self.begin_edit(entries, index);
                        }
                        if ui
                            .button(theme::icon_text(theme::icons::TRASH))
                            .on_hover_text("Delete term")
                            .clicked()
                        {
                            delete = Some(index);
                        }
                        // The alias count is the row's only hint that an entry
                        // does more than its term suggests; without it aliases
                        // are invisible until something they caused looks wrong.
                        let count = entries[index].aliases.len();
                        let open = self.expanded() == Some(index);
                        // A count worth noticing is a Spellbook-hued chip; with
                        // none, the quieter "Advanced" link opens the editor.
                        let toggle = match count {
                            0 => ui.link(RichText::new("Advanced").small().weak()),
                            n => {
                                let label = if n == 1 {
                                    "1 alias".to_string()
                                } else {
                                    format!("{n} aliases")
                                };
                                let chip = ui.add(theme::chip_button(
                                    ui.style(),
                                    theme::Hue::Violet,
                                    &label,
                                    None,
                                ));
                                theme::focus_ring(ui, &chip);
                                chip
                            }
                        };
                        if toggle
                            .on_hover_text("Misheard spellings corrected to this term")
                            .clicked()
                        {
                            self.expand_aliases((!open).then_some(index));
                        }
                    });
                    changed |= self.alias_editor(ui, entries, index);
                    theme::fading_rule(ui, theme::ROW_GAP);
                }
            });
        if let Some(index) = delete {
            self.remove_entry(entries, index);
            changed = true;
        }
        changed
    }

    fn alias_editor(&mut self, ui: &mut Ui, entries: &mut [SpellbookEntry], index: usize) -> bool {
        let Some(editor) = self.aliases.as_mut().filter(|e| e.open && e.row == index) else {
            return false;
        };
        // A new or shifted row can reuse a deleted field's egui undo history.
        let id = Id::unique(("spellbook-row-alias", index));
        if editor.widget.replace(id) != Some(id) {
            TextEdit::store_state(ui.ctx(), id, Default::default());
        }
        let mut changed = false;
        let mut remove: Option<usize> = None;
        let new_alias = &mut editor.draft;
        ui.indent(("aliases", index), |ui| {
            for (i, alias) in entries[index].aliases.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(alias).monospace().small());
                    if ui
                        .small_button(theme::icon_text(theme::icons::X))
                        .on_hover_text("Remove this spelling")
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
            }
            let mut submit = false;
            ui.horizontal(|ui| {
                let response = ui.add(
                    TextEdit::singleline(new_alias)
                        .id(id)
                        .hint_text("what Hark heard")
                        .desired_width(220.0),
                );
                if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    submit = true;
                    response.request_focus();
                }
                if ui
                    .add_enabled(!new_alias.trim().is_empty(), egui::Button::new("Add"))
                    .clicked()
                {
                    submit = true;
                }
            });
            alias_warning(ui, new_alias);
            if submit {
                changed |= add_alias(&mut entries[index], new_alias);
                new_alias.clear();
            }
        });
        if let Some(i) = remove {
            self.remove_alias(entries, index, i);
            changed = true;
        }
        changed
    }
}

#[derive(PartialEq, Eq)]
pub enum AddedChoice {
    Undo,
    Dismiss,
}

/// The "Added X" confirmation with its one-click Undo, shared by this page and
/// History (the handoff returns there). `dismissable` adds a way to clear it
/// without undoing, for where it would otherwise stay up indefinitely.
pub fn added_line(ui: &mut Ui, term: &str, dismissable: bool) -> Option<AddedChoice> {
    let mut choice = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(
            theme::icon_text(theme::icons::CHECK)
                .small()
                .color(theme::success(ui.visuals())),
        );
        ui.label(
            RichText::new(format!("Added \u{201C}{term}\u{201D}"))
                .small()
                .color(theme::success(ui.visuals())),
        );
        if ui.link(RichText::new("Undo").small()).clicked() {
            choice = Some(AddedChoice::Undo);
        }
        if dismissable && ui.link(RichText::new("Dismiss").small().weak()).clicked() {
            choice = Some(AddedChoice::Dismiss);
        }
    });
    choice
}

/// Warn, never block, when an alias is made entirely of common words: it would
/// fire on ordinary speech. The user may still know better than the guard --
/// niche jargon really can be spelled like a common word -- so this informs the
/// decision rather than overriding it.
fn alias_warning(ui: &mut Ui, alias: &str) {
    if !is_common_word(alias) {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(
            theme::icon_text(theme::icons::WARNING)
                .small()
                .color(theme::warning(ui.visuals())),
        );
        ui.label(
            RichText::new(
                "That is an everyday word, so this would fire whenever you say it. \
                 Use a longer phrase if you can.",
            )
            .small()
            .weak(),
        );
    });
}

#[cfg(test)]
mod tests;
