//! The History panel (spec §3.7/§3.11): search-as-you-type toolbar, day
//! group headers, expandable rows with copy/delete, clear-all behind a
//! confirm, and honest empty states.
//!
//! The list renders from a cached window of reader-connection queries keyed
//! on (write generation, search, loaded pages); it re-queries only when that
//! key changes, so idle frames never touch the database. Searches run on the
//! search thread instead (`live_search.rs`). Day headers and expandable rows
//! have different heights, which rules out `ScrollArea::show_rows`. Windowed
//! LIMIT queries and "Show more" bound the work, with the retention cap
//! bounding the worst case.

pub(crate) mod recovery;
mod row;
#[cfg(test)]
mod search_tests;
mod selection;

use crate::storage::{EntryKey, StorageCmd, StorageHandle};
use crate::theme;
use crate::ui::format::plural;
use crate::ui::live_search::LiveSearch;
use crate::ui::selectable::Selection;
use crate::ui::spellbook::{added_line, AddedChoice};
use crate::ui::{format, widgets};
use egui::{
    Align, Color32, Key, KeyboardShortcut, Layout, Modifiers, RichText, ScrollArea, TextEdit, Ui,
};
use hark_store::{Entry, EntrySearch, StoreError};
use jiff::tz::TimeZone;

const PAGE_SIZE: u32 = 100;
const SEARCH_SHORTCUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);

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
    /// All stored rows (distinguishes "no dictations yet" from "no match").
    total: u64,
    /// Windows loaded; grows via "Show more", resets when the search edits.
    pages: u32,
    /// (search, pages) the cache answers. While another search runs, the
    /// cache stays as it was.
    shown: Option<(String, u32)>,
    /// The write generation the cache was last checked against.
    shown_generation: u64,
    live: LiveSearch<(String, u32), EntrySearch>,
    /// Reader query failure; sticky until a query succeeds.
    fetch_error: Option<String>,
    /// Expanded row; at most one, Esc or re-click collapses.
    expanded: Option<EntryKey>,
    /// Row whose "Copied" affirmation is showing (it fades to invisible).
    copied: Option<EntryKey>,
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
            shown: None,
            shown_generation: 0,
            live: LiveSearch::new(),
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
            self.confirm = None;
            widgets::empty_state(
                ui,
                theme::icons::WARNING,
                "History is unavailable.",
                unavailable.unwrap_or("The local database could not be opened."),
            );
            return None;
        };
        self.refresh(storage);

        if self.confirm.is_none() && ui.input_mut(|i| i.consume_shortcut(&SEARCH_SHORTCUT)) {
            self.focus_search = true;
        }
        self.toolbar(ui);

        // Clear all belongs to the toolbar, even when the results are empty,
        // still loading, or unreadable. Never defer a modal until rows arrive.
        if let Some(confirm) = &mut self.confirm {
            match confirm.show(ui, "history-clear") {
                Some(true) => {
                    storage.send(StorageCmd::ClearEntries);
                    self.expanded = None;
                    self.confirm = None;
                    return Some(Intent::Cleared);
                }
                Some(false) => self.confirm = None,
                None => {}
            }
        } else if self.expanded.is_some() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.expanded = None;
        }

        if let Some(error) = &self.fetch_error {
            widgets::empty_state(ui, theme::icons::WARNING, "History cannot be read.", error);
            return None;
        }
        if self.total == 0 {
            widgets::empty_state(
                ui,
                theme::icons::CLOCK_COUNTER_CLOCKWISE,
                "Your next thought starts here.",
                &format!(
                    "Hold {} and speak into any text field.",
                    hark_hotkey::pretty_chord(chord)
                ),
            );
            return None;
        }
        if self.matching == 0 && (self.waiting() || self.live.searching()) {
            // Not "No matches" until a finished search says so.
            widgets::empty_state(
                ui,
                theme::icons::MAGNIFYING_GLASS,
                "Searching…",
                "Search covers both the raw transcript and the final text.",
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
        let generation = storage.generation();
        let wanted = (self.search.trim().to_string(), self.pages);
        if wanted.0.is_empty() {
            // Read here and now: it is one page, and the last search's rows
            // must not linger under an empty box.
            self.live.stop();
            if self.shown.as_ref() == Some(&wanted) && self.shown_generation == generation {
                return;
            }
            let reader = storage.reader();
            let fetch = || -> Result<EntrySearch, StoreError> {
                let total = reader.entry_count(None)?;
                Ok(EntrySearch {
                    entries: reader.entries(None, self.pages * PAGE_SIZE, 0)?,
                    matching: total,
                    total,
                })
            };
            let fetched = fetch().map_err(|e| {
                log::error!("history query failed: {e}");
                e.to_string()
            });
            self.take(fetched, wanted, generation);
            return;
        }

        let landed = self
            .live
            .poll(wanted.clone(), generation, |(query, pages)| {
                storage.search().entries(query, pages * PAGE_SIZE)
            });
        if let Some(landed) = landed {
            self.take(landed.result, wanted, landed.generation);
        }
        // The search that includes the newest writes is still running, but a
        // row deleted meanwhile must not stay on screen until it is done.
        if self.shown_generation != generation {
            if let Err(e) = self.drop_deleted(storage) {
                log::error!("history query failed: {e}");
                self.fetch_error = Some(e.to_string());
            }
            self.shown_generation = generation;
        }
    }

    /// Show an answer. The key is set even on failure so a broken reader is
    /// not re-queried every frame; the next write (or search edit) retries
    /// naturally.
    fn take(&mut self, result: Result<EntrySearch, String>, shown: (String, u32), generation: u64) {
        match result {
            Ok(found) => {
                self.entries = found.entries;
                self.matching = found.matching;
                self.total = found.total;
                self.fetch_error = None;
                self.collapse_missing();
            }
            Err(e) => self.fetch_error = Some(e),
        }
        self.shown = Some(shown);
        self.shown_generation = generation;
    }

    fn drop_deleted(&mut self, storage: &StorageHandle) -> Result<(), StoreError> {
        let reader = storage.reader();
        self.total = reader.entry_count(None)?;
        let mut kept = Vec::with_capacity(self.entries.len());
        for entry in std::mem::take(&mut self.entries) {
            if reader.entry_exists(entry.id, entry.ts_ms)? {
                kept.push(entry);
            } else {
                self.matching = self.matching.saturating_sub(1);
            }
        }
        self.entries = kept;
        // Matches past the loaded page may have gone too.
        self.matching = self.matching.min(self.total);
        self.collapse_missing();
        Ok(())
    }

    /// A deleted or pruned row cannot stay expanded.
    fn collapse_missing(&mut self) {
        if let Some(key) = self.expanded {
            if !self
                .entries
                .iter()
                .any(|entry| EntryKey::from(entry) == key)
            {
                self.expanded = None;
            }
        }
    }

    /// The rows and counts do not answer what is in the search box yet.
    fn waiting(&self) -> bool {
        self.shown
            .as_ref()
            .is_none_or(|(query, _)| query != self.search.trim())
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let response = ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text(format!(
                        "Search dictations · {}",
                        ui.ctx().format_shortcut(&SEARCH_SHORTCUT)
                    ))
                    .desired_width(theme::TOOLBAR_SEARCH_WIDTH.min(ui.available_width() * 0.5)),
            );
            if self.focus_search {
                response.request_focus();
                self.focus_search = false;
            }
            if response.changed() {
                self.pages = 1;
                // `refresh` already ran this frame.
                ui.ctx().request_repaint();
            }

            let count = if self.waiting() {
                "Searching…".to_string()
            } else if self.search.trim().is_empty() {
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
                    self.confirm_clear();
                }
            });
        });
        ui.add_space(theme::ROW_GAP);
    }

    fn confirm_clear(&mut self) {
        // The writer clears everything, including dictations that arrive
        // while the dialog is open. No snapshot count can guarantee its scope.
        self.confirm = Some(widgets::Confirm::new(
            "Clear history?",
            "Deletes all history entries from this device. Lifetime stats are untouched.",
            "Delete all history entries",
        ));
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
                        selection::holds_selection(entry, self.expanded == Some(entry.into()), sel)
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
                        ui.label(RichText::new(day.to_uppercase()).small().weak());
                        ui.add_space(2.0);
                        last_day = Some(day);
                    }
                    let key = EntryKey::from(entry);
                    let expanded = self.expanded == Some(key);
                    let copied = self.copied == Some(key);
                    // Own the text so the row can borrow `self.selection` mutably.
                    let selected = selection::selected_text(entry, expanded, &self.selection);
                    let view = row::RowView {
                        expanded,
                        copied,
                        selected: selected.as_deref(),
                    };
                    // Search results can replace a row between press and
                    // release. Its replacement must never inherit the click.
                    let response = ui.push_id(key, |ui| {
                        row::show(ui, entry, view, now_ms, &self.tz, &mut self.selection)
                    });
                    if let Some(a) = response.inner {
                        action = Some(a);
                    }
                }
                // Not over rows of another search: more of which one?
                if !self.waiting() && (self.entries.len() as u64) < self.matching {
                    ui.add_space(8.0);
                    ui.vertical_centered(|ui| {
                        let loaded = self.shown.as_ref().is_some_and(|(_, p)| *p == self.pages);
                        let more = egui::Button::new("Show more");
                        if ui.add_enabled(loaded, more).clicked() {
                            self.pages += 1;
                        }
                    });
                }
            });
        self.apply(action, ui, storage)
    }

    /// Returns the term the user asked to add, if any.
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
            Some(row::Action::Toggle(key)) => {
                self.expanded = if self.expanded == Some(key) {
                    None
                } else {
                    Some(key)
                };
            }
            Some(row::Action::Copy(key)) => {
                if let Some(entry) = self.entries.iter().find(|e| EntryKey::from(*e) == key) {
                    ui.ctx().copy_text(entry.final_text.clone());
                    self.copied = Some(key);
                    // Snap the affirmation to full opacity; it fades from
                    // here (row::show drives the decay). Stale invisible
                    // state is harmless, so it is never explicitly cleared.
                    ui.ctx()
                        .animate_value_with_time(row::copied_id(key), 1.0, 0.0);
                }
            }
            Some(row::Action::Delete(key)) => {
                storage.send(StorageCmd::DeleteEntry(key));
                if self.expanded == Some(key) {
                    self.expanded = None;
                }
            }
            None => {}
        }
        None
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
