//! The History panel (spec §3.7/§3.11): search-as-you-type toolbar, day
//! group headers, expandable rows with copy/delete, clear-all behind a
//! confirm, and honest empty states.
//!
//! The list renders from a cached window of reader-connection queries keyed
//! on (write generation, search, loaded pages); it re-queries only when that
//! key moves, so idle frames never touch the database. Planning called for
//! `ScrollArea::show_rows`, but that requires uniform row heights and this
//! list is deliberately heterogeneous (day headers, expandable rows):
//! windowed LIMIT queries plus a "Show more" sentinel bound the work
//! instead, and the retention cap bounds the worst case.

pub(crate) mod recovery;
mod row;
mod selection;

use crate::storage::{StorageCmd, StorageHandle};
use crate::theme;
use crate::ui::selectable::Selection;
use crate::ui::spellbook::{added_line, AddedChoice};
use crate::ui::{format, widgets};
use egui::{Align, Color32, Key, Layout, Modifiers, RichText, ScrollArea, TextEdit, Ui};
use hark_store::{Entry, StoreError};
use jiff::tz::TimeZone;

const PAGE_SIZE: u32 = 100;

/// What the page asks its caller to do; the page owns neither the Spellbook
/// nor navigation.
pub enum Intent {
    /// Open the Spellbook editor primed with this misheard span.
    AddTerm(String),
    /// Undo the add the notice above the list reports.
    UndoAdd,
    /// Stop reporting that add.
    DismissAdded,
    /// User cleared all history entries; forget cached last-dictation text.
    Cleared,
}

pub struct HistoryPage {
    search: String,
    /// Cached newest-first window (`pages * PAGE_SIZE` rows max).
    entries: Vec<Entry>,
    /// Rows matching the search (drives the count and "Show more").
    matching: u64,
    /// All stored rows (distinguishes "no dictations yet" from "no match",
    /// and gives Clear all its honest count).
    total: u64,
    /// Windows loaded; grows via "Show more", resets when the search edits.
    pages: u32,
    /// (generation, search, pages) the cache reflects.
    cache_key: Option<(u64, String, u32)>,
    /// Reader query failure; sticky until a query succeeds.
    fetch_error: Option<String>,
    /// Expanded row (entry id); at most one, Esc or re-click collapses.
    expanded: Option<i64>,
    /// Row whose "Copied" affirmation is showing (it fades to invisible).
    copied: Option<i64>,
    confirm: Option<widgets::Confirm>,
    focus_search: bool,
    tz: TimeZone,
    /// The one live text selection across the whole list: selecting in a
    /// second row must retire the first, so the page owns it rather than each
    /// row.
    selection: Option<Selection>,
}

impl HistoryPage {
    pub fn new() -> Self {
        HistoryPage {
            search: String::new(),
            entries: Vec::new(),
            matching: 0,
            total: 0,
            pages: 1,
            cache_key: None,
            fetch_error: None,
            expanded: None,
            copied: None,
            confirm: None,
            focus_search: false,
            tz: TimeZone::system(),
            selection: None,
        }
    }

    /// `added` is the term the user just sent to the Spellbook from here, if
    /// the notice for it is still up.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        storage: Option<&StorageHandle>,
        unavailable: Option<&str>,
        chord: &str,
        added: Option<&str>,
    ) -> Option<Intent> {
        recovery::show(ui);
        let Some(storage) = storage else {
            widgets::empty_state(
                ui,
                theme::icons::WARNING,
                "History is unavailable.",
                unavailable.unwrap_or("The local database could not be opened."),
            );
            return None;
        };
        self.refresh(storage);

        // Ctrl+F focuses search from anywhere on the page (spec §3.11).
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.focus_search = true;
        }
        self.toolbar(ui);

        if let Some(error) = &self.fetch_error {
            widgets::empty_state(ui, theme::icons::WARNING, "History cannot be read.", error);
            return None;
        }
        if self.total == 0 {
            widgets::empty_state(
                ui,
                theme::icons::CLOCK_COUNTER_CLOCKWISE,
                "Your next thought starts here.",
                &format!("Hold {chord} and speak into any text field."),
            );
            return None;
        }
        if self.matching == 0 {
            widgets::empty_state(
                ui,
                theme::icons::MAGNIFYING_GLASS,
                &format!("No matches for \"{}\".", self.search.trim()),
                "Search covers both the raw transcript and the final text.",
            );
            return None;
        }

        // After the early returns above, so a click on it can never be dropped
        // by one of them.
        let notice = added.and_then(|term| added_line(ui, term, true));
        let requested_term = self.list(ui, storage);

        // Esc collapses the expanded row, unless a modal owns Esc right now.
        if self.confirm.is_none()
            && self.expanded.is_some()
            && ui.input(|i| i.key_pressed(Key::Escape))
        {
            self.expanded = None;
        }
        let mut cleared = false;
        if let Some(confirm) = &mut self.confirm {
            match confirm.show(ui, "history-clear") {
                Some(true) => {
                    storage.send(StorageCmd::ClearEntries);
                    self.expanded = None;
                    self.confirm = None;
                    cleared = true;
                }
                Some(false) => self.confirm = None,
                None => {}
            }
        }
        if cleared {
            return Some(Intent::Cleared);
        }
        match (requested_term, notice) {
            (Some(term), _) => Some(Intent::AddTerm(term)),
            (None, Some(AddedChoice::Undo)) => Some(Intent::UndoAdd),
            (None, Some(AddedChoice::Dismiss)) => Some(Intent::DismissAdded),
            (None, None) => None,
        }
    }

    /// Re-query when the cache key moves (a write landed, the search edited,
    /// or another page was requested). One windowed query, newest first.
    fn refresh(&mut self, storage: &StorageHandle) {
        let key = (storage.generation(), self.search.clone(), self.pages);
        if self.cache_key.as_ref() == Some(&key) {
            return;
        }
        let reader = storage.reader();
        let search = Some(self.search.as_str()).filter(|s| !s.trim().is_empty());
        let fetch = || -> Result<(Vec<Entry>, u64, u64), StoreError> {
            Ok((
                reader.entries(search, self.pages * PAGE_SIZE, 0)?,
                reader.entry_count(search)?,
                reader.entry_count(None)?,
            ))
        };
        match fetch() {
            Ok((entries, matching, total)) => {
                self.entries = entries;
                self.matching = matching;
                self.total = total;
                self.fetch_error = None;
                // A deleted or pruned row cannot stay expanded.
                if let Some(id) = self.expanded {
                    if !self.entries.iter().any(|e| e.id == id) {
                        self.expanded = None;
                    }
                }
            }
            Err(e) => {
                log::error!("history query failed: {e}");
                self.fetch_error = Some(e.to_string());
            }
        }
        // Set even on failure so a broken reader is not re-queried every
        // frame; the next write (or search edit) retries naturally.
        self.cache_key = Some(key);
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let response = ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text("Search dictations · Ctrl+F")
                    .desired_width(theme::TOOLBAR_SEARCH_WIDTH.min(ui.available_width() * 0.5)),
            );
            if self.focus_search {
                response.request_focus();
                self.focus_search = false;
            }
            if response.changed() {
                self.pages = 1;
            }

            let count = if self.search.trim().is_empty() {
                plural(self.total, "dictation")
            } else {
                plural(self.matching, "match")
            };
            ui.label(RichText::new(count).small().weak());

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Quiet danger button: destructive intent named, no fill.
                let clear = egui::Button::new(
                    RichText::new("Clear all").color(theme::danger(ui.visuals())),
                )
                .fill(Color32::TRANSPARENT);
                if ui.add_enabled(self.total > 0, clear).clicked() {
                    self.confirm = Some(widgets::Confirm::new(
                        "Clear history?",
                        format!(
                            "Deletes {} from this device. Lifetime stats are untouched.",
                            plural(self.total, "entry")
                        ),
                        format!("Delete {}", plural(self.total, "entry")),
                    ));
                }
            });
        });
        ui.add_space(theme::ROW_GAP);
    }

    /// Returns a term the user asked to add, propagated from a row.
    fn list(&mut self, ui: &mut Ui, storage: &StorageHandle) -> Option<String> {
        let now_ms = jiff::Timestamp::now().as_millisecond();
        let mut action = None;
        ScrollArea::vertical()
            .id_salt("history-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // A selection on text no longer on screen (row collapsed,
                // entry deleted or pruned, search narrowed) must not keep the
                // Add button live.
                if let Some(sel) = &self.selection {
                    let shown = self.entries.iter().any(|entry| {
                        selection::holds_selection(entry, self.expanded == Some(entry.id), sel)
                    });
                    if !shown {
                        self.selection = None;
                    }
                }
                let mut last_day: Option<String> = None;
                for entry in &self.entries {
                    let day = format::day_label(entry.ts_ms, now_ms, &self.tz);
                    if last_day.as_deref() != Some(day.as_str()) {
                        ui.add_space(if last_day.is_some() { 18.0 } else { 2.0 });
                        // Uppercase micro-heading, muted (Nocturne day group).
                        ui.label(RichText::new(day.to_uppercase()).small().weak());
                        ui.add_space(2.0);
                        last_day = Some(day);
                    }
                    let expanded = self.expanded == Some(entry.id);
                    let copied = self.copied == Some(entry.id);
                    // Snapped here rather than inside the row because the
                    // action cluster is laid out above the transcript that
                    // owns the selection. Owned, so the immutable borrow of
                    // `self.selection` ends before the row takes it mutably.
                    let selected = selection::selected_text(entry, expanded, &self.selection);
                    let view = row::RowView {
                        expanded,
                        copied,
                        selected: selected.as_deref(),
                    };
                    if let Some(a) =
                        row::show(ui, entry, view, now_ms, &self.tz, &mut self.selection)
                    {
                        action = Some(a);
                    }
                }
                if (self.entries.len() as u64) < self.matching {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        if ui.button("Show more").clicked() {
                            self.pages += 1;
                        }
                    });
                }
            });
        self.apply(action, ui, storage)
    }

    /// Returns the term the user asked to add, for the caller to hand to the
    /// Spellbook page (this page owns neither settings nor navigation).
    fn apply(
        &mut self,
        action: Option<row::Action>,
        ui: &Ui,
        storage: &StorageHandle,
    ) -> Option<String> {
        match action {
            Some(row::Action::AddTerm(term)) => {
                // The selection has served its purpose; leaving it highlighted
                // after navigating away reads as still-pending.
                self.selection = None;
                return Some(term);
            }
            Some(row::Action::Toggle(id)) => {
                self.expanded = if self.expanded == Some(id) {
                    None
                } else {
                    Some(id)
                };
            }
            Some(row::Action::Copy(id)) => {
                if let Some(entry) = self.entries.iter().find(|e| e.id == id) {
                    ui.ctx().copy_text(entry.final_text.clone());
                    self.copied = Some(id);
                    // Snap the affirmation to full opacity; it fades from
                    // here (row::show drives the decay). Stale invisible
                    // state is harmless, so it is never explicitly cleared.
                    ui.ctx()
                        .animate_value_with_time(row::copied_id(id), 1.0, 0.0);
                }
            }
            Some(row::Action::Delete(id)) => {
                storage.send(StorageCmd::DeleteEntry(id));
                if self.expanded == Some(id) {
                    self.expanded = None;
                }
            }
            None => {}
        }
        None
    }
}

/// "1 dictation" / "214 dictations" / "1 match" / "3 matches" / "5 entries".
fn plural(n: u64, noun: &str) -> String {
    let formatted = format::count(n as i64);
    if n == 1 {
        return format!("{formatted} {noun}");
    }
    match noun {
        "match" => format!("{formatted} matches"),
        "entry" => format!("{formatted} entries"),
        _ => format!("{formatted} {noun}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plural_handles_the_irregular_nouns() {
        assert_eq!(plural(1, "dictation"), "1 dictation");
        assert_eq!(plural(2, "dictation"), "2 dictations");
        assert_eq!(plural(1, "match"), "1 match");
        assert_eq!(plural(3, "match"), "3 matches");
        assert_eq!(plural(1, "entry"), "1 entry");
        assert_eq!(plural(1_214, "entry"), "1,214 entries");
    }
}
