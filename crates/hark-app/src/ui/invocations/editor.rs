//! The invocation editor: trigger, scope, expansion, and a test panel.
//!
//! Commits on an explicit **Save** and never on `lost_focus` the way the
//! spellbook editor does. Focus is lost by clicking a scrollbar or
//! alt-tabbing, and every commit here runs `save_to_disk` plus a full
//! `pipeline.start()` -- hook, worker, and capture restart, including a
//! keychain read. That is far too much to fire by accident, and a
//! half-typed multi-line expansion would be written to disk.

use crate::theme;
use egui::{RichText, TextEdit, Ui};
use hark_config::{Invocation, Scope};
use hark_spellbook::{Expander, MIN_TRIGGER_WORDS};

use super::aliases;

/// What the editor did this frame.
pub enum Outcome {
    /// Still editing.
    Open,
    Cancelled,
    /// Save pressed: the entry, and the row index it replaces (`None` = new).
    Saved(Invocation, Option<usize>),
    /// Delete pressed on an existing row.
    Deleted(usize),
}

pub struct Draft {
    /// The row being edited; `None` for a new entry.
    index: Option<usize>,
    phrase: String,
    /// Exact alternate transcriptions for `phrase`.
    aliases: Vec<String>,
    new_alias: String,
    expansion: String,
    scope: Scope,
    /// "Type what you'd say" test input.
    probe: String,
    /// Rebuild only for trigger, alternate, or scope changes. Building the
    /// matcher encodes each trigger phonetically.
    preview: Option<Expander>,
}

impl Draft {
    pub fn new_entry() -> Self {
        Draft {
            index: None,
            phrase: String::new(),
            aliases: Vec::new(),
            new_alias: String::new(),
            expansion: String::new(),
            // New entries default to whole-dictation: the scope that cannot
            // fire mid-sentence by accident.
            scope: Scope::Utterance,
            probe: String::new(),
            preview: None,
        }
    }

    pub fn existing(index: usize, entry: &Invocation) -> Self {
        Draft {
            index: Some(index),
            phrase: entry.phrase.clone(),
            aliases: entry.aliases.clone(),
            new_alias: String::new(),
            expansion: entry.expansion.clone(),
            scope: entry.scope,
            probe: String::new(),
            preview: None,
        }
    }

    /// A draft survives navigation. The test panel's probe is never saved.
    pub(super) fn has_unsaved_edits(&self, entries: &[Invocation]) -> bool {
        if !self.new_alias.trim().is_empty() {
            return true;
        }
        match self.index {
            Some(index) => entries.get(index).is_none_or(|entry| {
                self.phrase != entry.phrase
                    || self.aliases != entry.aliases
                    || self.expansion != entry.expansion
                    || self.scope != entry.scope
            }),
            None => {
                !self.phrase.is_empty()
                    || !self.aliases.is_empty()
                    || !self.expansion.is_empty()
                    || self.scope != Scope::Utterance
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, entries: &[Invocation]) -> Outcome {
        let mut outcome = Outcome::Open;

        egui::ScrollArea::vertical()
            .id_salt("invocation-editor")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.label(
                    RichText::new(if self.index.is_some() {
                        "Edit invocation"
                    } else {
                        "New invocation"
                    })
                    .text_style(theme::subheading()),
                );
                ui.add_space(10.0);

                self.trigger_field(ui);
                ui.add_space(10.0);
                if aliases::show(
                    ui,
                    &self.phrase,
                    &mut self.aliases,
                    &mut self.new_alias,
                    entries,
                    self.index,
                ) {
                    self.preview = None;
                }
                let problem = self.problem(entries);
                if let Some(problem) = &problem {
                    super::reason_line(ui, theme::danger(ui.visuals()), problem);
                }
                ui.add_space(theme::SECTION_GAP);

                self.scope_field(ui);
                ui.add_space(theme::SECTION_GAP);
                self.expansion_field(ui);
                ui.add_space(theme::SECTION_GAP);
                theme::card(ui, |ui| self.test_panel(ui));
                ui.add_space(16.0);

                ui.horizontal(|ui| {
                    let saveable = problem.is_none() && !self.expansion.is_empty();
                    if ui
                        .add_enabled(
                            saveable,
                            theme::primary_button(ui.visuals(), "Save invocation"),
                        )
                        .clicked()
                    {
                        outcome = Outcome::Saved(
                            Invocation {
                                phrase: self.phrase.trim().to_string(),
                                aliases: self
                                    .aliases
                                    .iter()
                                    .map(|alias| alias.trim().to_string())
                                    .chain(
                                        (!self.new_alias.trim().is_empty())
                                            .then(|| self.new_alias.trim().to_string()),
                                    )
                                    .collect(),
                                expansion: self.expansion.clone(),
                                scope: self.scope,
                            },
                            self.index,
                        );
                    }
                    if ui.button("Cancel").clicked() {
                        outcome = Outcome::Cancelled;
                    }
                    if let Some(index) = self.index {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(theme::danger_button(ui.visuals(), "Delete"))
                                .clicked()
                            {
                                outcome = Outcome::Deleted(index);
                            }
                        });
                    }
                });
            });

        outcome
    }

    fn trigger_field(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("When I say").text_style(theme::subheading()));
        ui.label(
            RichText::new("The phrase you'll speak. Two words or more.")
                .small()
                .weak(),
        );
        ui.add_space(4.0);
        let response = ui.add(
            TextEdit::singleline(&mut self.phrase)
                .hint_text("access granted")
                .desired_width(320.0),
        );
        if response.changed() {
            self.preview = None;
        }
    }

    /// Two radio buttons with plain-language labels, plus the one
    /// consequence the user cannot discover on their own.
    fn scope_field(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Fire when").text_style(theme::subheading()));
        ui.add_space(4.0);
        let mut scope = self.scope;
        ui.radio_value(
            &mut scope,
            Scope::Utterance,
            "That phrase is the whole dictation",
        );
        ui.radio_value(
            &mut scope,
            Scope::Anywhere,
            "That phrase appears anywhere in the sentence",
        );
        if scope != self.scope {
            self.scope = scope;
            self.preview = None;
        }
        if self.scope == Scope::Anywhere {
            ui.add_space(2.0);
            ui.label(
                RichText::new(
                    "Anywhere also means this dictation skips your cleanup voice, so \
                     filler words around the inserted text stay as spoken.",
                )
                .small()
                .weak(),
            );
        }
    }

    fn expansion_field(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Type this").text_style(theme::subheading()));
        ui.label(
            RichText::new("Injected exactly as written, line breaks and all.")
                .small()
                .weak(),
        );
        ui.add_space(4.0);
        ui.add(
            TextEdit::multiline(&mut self.expansion)
                .desired_rows(6)
                .desired_width(f32::INFINITY),
        );
    }

    /// "Would this fire?" against the real matcher, so the answer is the
    /// truth rather than a second implementation's opinion.
    fn test_panel(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Try it").text_style(theme::subheading()));
        ui.add_space(4.0);
        ui.add(
            TextEdit::singleline(&mut self.probe)
                .hint_text("Type what you'd say")
                .desired_width(320.0),
        );
        if self.probe.trim().is_empty() {
            return;
        }

        let preview = self.preview.get_or_insert_with(|| {
            let scope = match self.scope {
                Scope::Utterance => hark_spellbook::Scope::Utterance,
                Scope::Anywhere => hark_spellbook::Scope::Anywhere,
            };
            let mut aliases = self.aliases.clone();
            if !self.new_alias.trim().is_empty() {
                aliases.push(self.new_alias.trim().to_string());
            }
            // Matching needs a non-empty expansion to arm. Only the trigger
            // and score are displayed, even while the user edits the text.
            Expander::with_aliases(&[(self.phrase.clone(), aliases, " ".to_owned(), scope)])
        });

        ui.add_space(4.0);
        if preview.expand(&self.probe).fired.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.label(theme::icon_text(theme::icons::CHECK).color(theme::success(ui.visuals())));
                ui.label(RichText::new("Would fire").color(theme::success(ui.visuals())));
            });
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::icon_text(theme::icons::X).weak());
            ui.label(RichText::new("Would not fire").weak());
        });
        if let Some(hint) = miss_hint(preview, self.scope, &self.probe) {
            ui.label(RichText::new(hint).small().weak());
        }
    }

    /// Why Save is disabled, or `None` when the trigger is usable. Mirrors
    /// the expander's build-time gate via the same tokenizer.
    fn problem(&self, entries: &[Invocation]) -> Option<String> {
        if self.phrase.trim().is_empty() {
            return Some("Enter a trigger phrase.".to_string());
        }
        if hark_spellbook::phrase_word_count(&self.phrase) < MIN_TRIGGER_WORDS {
            return Some(
                "A trigger needs at least two words \u{2014} one-word triggers fire \
                 against ordinary speech."
                    .to_string(),
            );
        }
        aliases::entry_problem(
            &self.phrase,
            &self.aliases,
            &self.new_alias,
            entries,
            self.index,
        )
    }
}

/// Called only after the real matcher declined the draft. An exact window
/// (including an alternate) can then only have failed the scope check.
fn miss_hint(preview: &Expander, scope: Scope, probe: &str) -> Option<String> {
    let (phrase, score) = preview.closest(probe)?;
    if scope == Scope::Utterance && score == 1.0 {
        return Some(
            "The phrase matches, but it must be the whole dictation. Try it without the extra words."
                .to_string(),
        );
    }
    (score > 0.7).then(|| format!("Closest match \"{phrase}\" at {:.0}%.", score * 100.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(phrase: &str) -> Invocation {
        Invocation {
            phrase: phrase.to_string(),
            aliases: Vec::new(),
            expansion: "text".to_string(),
            scope: Scope::Utterance,
        }
    }

    fn draft(phrase: &str) -> Draft {
        let mut d = Draft::new_entry();
        d.phrase = phrase.to_string();
        d
    }

    #[test]
    fn restart_waits_for_invocation_edits_but_not_a_test_probe() {
        let mut saved = hark_config::Invocations {
            entries: vec![entry("access granted")],
        };
        let mut page = super::super::InvocationsPage::new();
        let mut new = Draft::new_entry();
        new.probe = "just testing".into();
        assert!(!new.has_unsaved_edits(&saved.entries));
        new.expansion = "unfinished".into();
        page.draft = Some(new);
        assert!(page.has_unsaved_edits(&saved));
        page.apply_outcome(&mut saved.entries, Outcome::Cancelled);
        assert!(!page.has_unsaved_edits(&saved));

        let mut existing = Draft::existing(0, &saved.entries[0]);
        assert!(!existing.has_unsaved_edits(&saved.entries));
        existing.new_alias = "another phrase".into();
        assert!(existing.has_unsaved_edits(&saved.entries));
        existing.new_alias.clear();
        existing.scope = Scope::Anywhere;
        assert!(existing.has_unsaved_edits(&saved.entries));
        existing.scope = Scope::Utterance;
        assert!(!existing.has_unsaved_edits(&saved.entries));
        page.set_notice(Some("Save failed".into()));
        assert!(page.has_unsaved_edits(&saved));
        page.set_notice(None);
        assert!(!page.has_unsaved_edits(&saved));
    }

    #[test]
    fn a_blank_or_one_word_trigger_blocks_save() {
        assert!(draft("").problem(&[]).unwrap().contains("Enter a trigger"));
        assert!(draft("   ").problem(&[]).is_some());
        assert!(draft("granted").problem(&[]).unwrap().contains("two words"));
    }

    #[test]
    fn a_two_word_trigger_is_accepted() {
        assert_eq!(draft("access granted").problem(&[]), None);
        // Hyphens split, matching the expander's tokenizer.
        assert_eq!(draft("access-granted").problem(&[]), None);
    }

    #[test]
    fn an_embedded_trigger_or_alternate_explains_the_scope_instead_of_reporting_a_near_miss() {
        let preview = Expander::with_aliases(&[(
            "access granted".into(),
            vec!["a cess granted".into()],
            " ".into(),
            hark_spellbook::Scope::Utterance,
        )]);
        for probe in ["please access granted now", "a cess granted—thanks"] {
            assert!(preview.expand(probe).fired.is_none());
            let hint = miss_hint(&preview, Scope::Utterance, probe).unwrap();
            assert!(hint.contains("whole dictation"));
            assert!(!hint.contains('%'));
        }
        let hint = miss_hint(&preview, Scope::Utterance, "access grantor").unwrap();
        assert!(hint.contains('%'));
    }

    #[test]
    fn a_duplicate_trigger_blocks_save() {
        let existing = [entry("access granted")];
        let problem = draft("Access-Granted!").problem(&existing).unwrap();
        assert!(problem.contains("already uses"));
    }

    #[test]
    fn editing_a_row_does_not_clash_with_itself() {
        // The row being edited must not count as its own duplicate, or
        // every existing invocation would be uneditable.
        let existing = [entry("access granted"), entry("ticket closed")];
        let mut d = Draft::existing(0, &existing[0]);
        assert_eq!(d.problem(&existing), None);

        // It still clashes with a *different* row.
        d.phrase = "ticket closed".to_string();
        assert!(d.problem(&existing).is_some());
    }

    #[test]
    fn new_entries_default_to_whole_dictation_scope() {
        assert_eq!(Draft::new_entry().scope, Scope::Utterance);
    }

    #[test]
    fn existing_entries_load_their_own_values() {
        let source = Invocation {
            phrase: "ticket closed".to_string(),
            aliases: vec!["take it closed".to_string()],
            expansion: "Closing this out.\nThanks!".to_string(),
            scope: Scope::Anywhere,
        };
        let d = Draft::existing(3, &source);
        assert_eq!(d.index, Some(3));
        assert_eq!(d.phrase, "ticket closed");
        assert_eq!(d.aliases, ["take it closed"]);
        assert_eq!(d.expansion, "Closing this out.\nThanks!");
        assert_eq!(d.scope, Scope::Anywhere);
    }
}
