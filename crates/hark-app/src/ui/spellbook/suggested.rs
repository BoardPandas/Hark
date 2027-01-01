//! The Suggested section: terms found by [`super::check`], waiting for the
//! user to add or dismiss them. Nothing joins the Spellbook on its own.

use super::check::{now_ms, Check, Notice};
use super::edit::is_common_word;
use super::SpellbookPage;
use crate::storage::suggestions::SuggestionCmd;
use crate::storage::{StorageCmd, StorageHandle};
use crate::ui::settings::Section;
use crate::ui::{format, widgets};
use crate::{pipeline::PipelineStatus, theme};
use egui::{RichText, Ui};
use hark_config::{CleanupResolution, Settings, SpellbookEntry, VoiceName};
use hark_spellbook::Route;
use hark_store::{Suggestion, SuggestionStatus};

/// More than this at once is homework. The rest move up as these are answered.
const SHOWN: usize = 5;

/// A suggestion and what adding it takes, routed against the Spellbook as it is
/// now. No `Debug`: transcript content.
struct Row {
    suggestion: Suggestion,
    needs_alias: bool,
}

#[derive(Default)]
pub struct Suggested {
    check: Check,
    rows: Vec<Row>,
    checked_at_ms: Option<i64>,
    /// The storage generation and Spellbook the fields above were read for.
    read_for: Option<(u64, Vec<SpellbookEntry>)>,
    /// Answers not yet stored. An accepted term is held here until the
    /// Spellbook file is saved, so a failed save cannot lose the suggestion.
    answers: Vec<(i64, SuggestionStatus)>,
}

enum Choice {
    Add,
    Dismiss,
}

impl Suggested {
    pub(super) fn answer(&mut self, id: i64, status: SuggestionStatus) {
        self.answers.push((id, status));
        self.rows.retain(|row| row.suggestion.id != id);
        if status == SuggestionStatus::Pending {
            self.read_for = None;
        }
    }

    fn refresh(&mut self, storage: &StorageHandle, entries: &[SpellbookEntry]) {
        let generation = storage.generation();
        if self
            .read_for
            .as_ref()
            .is_some_and(|(g, e)| *g == generation && e == entries)
        {
            return;
        }
        self.read_for = Some((generation, entries.to_vec()));
        let store = storage.reader();
        match (store.pending_suggestions(), store.suggestions_checked_at()) {
            (Ok(pending), Ok(checked_at_ms)) => {
                self.rows = rows(pending, entries, &self.answers);
                self.checked_at_ms = checked_at_ms;
            }
            (Err(e), _) | (_, Err(e)) => log::warn!("spellbook suggestions not readable: {e}"),
        }
    }
}

/// What to show: pending, not answered this moment, and still a change.
fn rows(
    pending: Vec<Suggestion>,
    entries: &[SpellbookEntry],
    answers: &[(i64, SuggestionStatus)],
) -> Vec<Row> {
    let entries: Vec<(String, Vec<String>)> = entries
        .iter()
        .map(|e| (e.term.clone(), e.aliases.clone()))
        .collect();
    pending
        .into_iter()
        .filter(|s| {
            let latest = answers.iter().rev().find(|(id, _)| *id == s.id);
            latest.is_none_or(|(_, status)| *status == SuggestionStatus::Pending)
        })
        .filter_map(|suggestion| {
            let needs_alias =
                match hark_spellbook::route(&entries, &suggestion.heard, &suggestion.term) {
                    Route::Corrected => return None,
                    Route::Term => false,
                    Route::Alias => true,
                };
            Some(Row {
                suggestion,
                needs_alias,
            })
        })
        .collect()
}

/// An alias made only of everyday words changes them every time they are said.
fn is_everyday(phrase: &str) -> bool {
    let mut words = phrase.split_whitespace().peekable();
    words.peek().is_some()
        && words.all(|w| is_common_word(w) || hark_spellbook::is_ordinary_english(w))
}

impl SpellbookPage {
    /// From `App::logic`: run the daily check and store the user's answers.
    pub fn tick_suggestions(
        &mut self,
        ctx: &egui::Context,
        settings: &Settings,
        storage: Option<&StorageHandle>,
        status: &PipelineStatus,
    ) {
        let busy = matches!(
            status,
            PipelineStatus::Recording
                | PipelineStatus::HandsFree
                | PipelineStatus::Processing
                | PipelineStatus::LoadingModel
        );
        self.suggested.check.tick(ctx, settings, storage, !busy);
        // A notice means the Spellbook file was not saved.
        if let (Some(storage), None) = (storage, &self.notice) {
            for (id, status) in self.suggested.answers.drain(..) {
                storage.send(StorageCmd::Suggestions(SuggestionCmd::Answer {
                    id,
                    status,
                }));
            }
        }
    }

    /// Draw the section. Returns whether a term was added, and the Settings
    /// section to open when the user asked for one.
    pub fn show_suggestions(
        &mut self,
        ui: &mut Ui,
        settings: &mut Settings,
        storage: Option<&StorageHandle>,
    ) -> (bool, Option<Section>) {
        // Without storage there is no history; the History page says why.
        let Some(storage) = storage else {
            return (false, None);
        };
        if let Some((text, link, section)) = gate(settings) {
            let mut open = None;
            ui.horizontal_wrapped(|ui| {
                widgets::caption(ui, text);
                if ui.link(RichText::new(link).small()).clicked() {
                    open = Some(section);
                }
            });
            ui.add_space(theme::GAP);
            return (false, open);
        }
        self.suggested.refresh(storage, &settings.spellbook.entries);
        let mut start = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("SUGGESTED").small().weak());
            if self.suggested.check.is_running() {
                ui.add(egui::Spinner::new().size(16.0));
                widgets::caption(ui, "Checking your recent dictations");
                return;
            }
            widgets::caption(ui, self.suggested.summary(now_ms()));
            start = ui
                .link(RichText::new("Check now").small())
                .on_hover_text("Look through dictations Hark has not checked yet")
                .clicked();
        });
        if let Some(Notice::Failed(detail)) = self.suggested.check.notice() {
            widgets::inline_error(ui, &format!("Could not check your history: {detail}"));
        }
        if start {
            let ctx = ui.ctx().clone();
            self.suggested.check.start(&ctx, settings, storage);
        }
        let changed = self.suggestion_rows(ui, &mut settings.spellbook.entries);
        ui.add_space(theme::GAP);
        (changed, None)
    }

    fn suggestion_rows(&mut self, ui: &mut Ui, entries: &mut Vec<SpellbookEntry>) -> bool {
        if self.suggested.rows.is_empty() {
            return false;
        }
        let mut choice = None;
        theme::card(ui, |ui| {
            for (index, row) in self.suggested.rows.iter().take(SHOWN).enumerate() {
                if let Some(chosen) = suggestion_row(ui, row) {
                    choice = Some((index, chosen));
                }
            }
            if let Some(more @ 1..) = self.suggested.rows.len().checked_sub(SHOWN) {
                widgets::caption(ui, format!("{more} more after these"));
            }
        });
        let Some((index, choice)) = choice else {
            return false;
        };
        let row = self.suggested.rows.remove(index);
        match choice {
            Choice::Add => self.accept(entries, &row),
            Choice::Dismiss => {
                self.suggested
                    .answer(row.suggestion.id, SuggestionStatus::Dismissed);
                false
            }
        }
    }

    /// Through the same add, undo and save as a term the user typed.
    fn accept(&mut self, entries: &mut Vec<SpellbookEntry>, row: &Row) -> bool {
        let Suggestion {
            id, heard, term, ..
        } = &row.suggestion;
        let edited = self.finish_edit(entries);
        let alias = if row.needs_alias { heard.as_str() } else { "" };
        let added = self.add_term(entries, term, alias, Some(*id));
        self.suggested.answer(*id, SuggestionStatus::Accepted);
        edited | added
    }
}

impl Suggested {
    fn summary(&self, now_ms: i64) -> String {
        if matches!(self.check.notice(), Some(Notice::NothingNew)) {
            return "No new dictations since the last check.".into();
        }
        let Some(at) = self.checked_at_ms else {
            return "Not checked yet. Hark checks once you have 20 new dictations.".into();
        };
        let checked = format!("Checked {}", format::relative_time(at, now_ms));
        if self.rows.is_empty() {
            format!("Nothing to suggest. {checked}.")
        } else {
            format!("{checked}.")
        }
    }
}

/// Why there are no suggestions to show, what to press, and where it leads.
fn gate(settings: &Settings) -> Option<(String, &'static str, Section)> {
    if !settings.history.suggest_terms {
        let offer = "Hark can look through your dictation history for terms it gets wrong.";
        return Some((offer.into(), "Set up suggestions", Section::Privacy));
    }
    if !settings.history.capture {
        let text = "Suggestions are on, but need saved dictation history, which is off.";
        return Some((text.into(), "Open Privacy settings", Section::Privacy));
    }
    match hark_config::resolve_cleanup_provider(
        &settings.provider,
        &settings.voice,
        VoiceName::Notes,
    ) {
        CleanupResolution::VerbatimWithWarning { reason } => Some((
            format!("Suggestions are on, but have no text provider. {reason}"),
            "Open Dictation settings",
            Section::Dictation,
        )),
        CleanupResolution::Resolved(_) | CleanupResolution::Verbatim => None,
    }
}

fn suggestion_row(ui: &mut Ui, row: &Row) -> Option<Choice> {
    let Suggestion {
        heard, term, seen, ..
    } = &row.suggestion;
    let mut choice = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(heard).monospace().small());
        widgets::caption(ui, "should be");
        ui.label(RichText::new(term).text_style(theme::subheading()));
        widgets::caption(
            ui,
            format!("· heard {}", format::plural((*seen).into(), "time")),
        );
        let effect = if row.needs_alias {
            format!("Add \u{201C}{term}\u{201D}, and change \u{201C}{heard}\u{201D} to it")
        } else {
            format!("Add \u{201C}{term}\u{201D} to your Spellbook")
        };
        if widgets::icon_button(ui, theme::icons::CHECK, "Add")
            .on_hover_text(effect)
            .clicked()
        {
            choice = Some(Choice::Add);
        }
        if widgets::icon_button(ui, theme::icons::X, "Dismiss")
            .on_hover_text("Do not suggest this again")
            .clicked()
        {
            choice = Some(Choice::Dismiss);
        }
    });
    if row.needs_alias && is_everyday(heard) {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                theme::icon_text(theme::icons::WARNING)
                    .small()
                    .color(theme::warning(ui.visuals())),
            );
            widgets::caption(
                ui,
                format!(
                    "\u{201C}{heard}\u{201D} is made of everyday words. Adding this changes them \
                     every time you say them."
                ),
            );
        });
    }
    choice
}

#[cfg(test)]
#[path = "suggested_tests.rs"]
mod tests;
