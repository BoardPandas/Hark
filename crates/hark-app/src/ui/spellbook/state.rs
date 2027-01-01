//! Editor and Undo state shared by the list, the book and History.

use super::edit::{add_entry, commit_edit, undo_add, Added};
use super::{AliasEditor, SpellbookEntry, SpellbookPage};

impl SpellbookPage {
    pub(super) fn expanded(&self) -> Option<usize> {
        self.aliases.as_ref().filter(|e| e.open).map(|e| e.row)
    }

    pub(super) fn expand_aliases(&mut self, index: Option<usize>) {
        if let Some(editor) = &mut self.aliases {
            editor.open = Some(editor.row) == index;
            if editor.open {
                return;
            }
        }
        if let Some(row) = index {
            self.aliases = Some(AliasEditor {
                row,
                draft: String::new(),
                open: true,
                widget: None,
            });
        }
    }

    /// An earlier row can be clicked before the old editor sees lost focus.
    pub(super) fn begin_edit(&mut self, entries: &mut [SpellbookEntry], index: usize) -> bool {
        let changed = self.finish_edit(entries);
        self.edit = Some((index, entries[index].term.clone()));
        self.edit_needs_focus = true;
        changed
    }

    /// Return the same persistence signal on focus loss, Done and navigation.
    pub(crate) fn finish_edit(&mut self, entries: &mut [SpellbookEntry]) -> bool {
        let Some((index, buffer)) = self.edit.take() else {
            return false;
        };
        self.edit_needs_focus = false;
        let added = self
            .last_added
            .as_mut()
            .filter(|a| a.index(entries) == Some(index));
        if !commit_edit(entries, index, &buffer) {
            return false;
        }
        if let Some(added) = added {
            added.term.clone_from(&entries[index].term);
        }
        true
    }

    pub(super) fn submit_add(&mut self, entries: &mut Vec<SpellbookEntry>) -> bool {
        if self.add.trim().is_empty() {
            // Enter surrenders focus even when the Add button is disabled.
            self.add_needs_focus = true;
            return false;
        }
        let edited = self.finish_edit(entries);
        let term = self.add.trim().to_owned();
        let alias = if self.add_advanced {
            self.add_alias.trim().to_owned()
        } else {
            String::new()
        };
        if !self.add_term(entries, &term, &alias, None) {
            return edited;
        }
        self.return_to_history |= self.primed_from.take().is_some();
        self.add.clear();
        self.add_alias.clear();
        true
    }

    /// The one way a term enters the Spellbook, typed or suggested: add it,
    /// offer Undo, and turn the book to it. False when nothing changed.
    pub(super) fn add_term(
        &mut self,
        entries: &mut Vec<SpellbookEntry>,
        term: &str,
        alias: &str,
        suggestion: Option<i64>,
    ) -> bool {
        let existing = entries.iter().position(|entry| entry.term == term);
        if !add_entry(entries, term, alias) {
            return false;
        }
        self.last_added = Some(Added {
            term: term.to_owned(),
            merged_alias: existing.map(|_| alias.to_owned()),
            suggestion,
        });
        // An open alias editor would pin the book to the old spread.
        self.expand_aliases(None);
        self.book.anchor = existing.unwrap_or(entries.len() - 1);
        true
    }

    pub fn undo_last(&mut self, entries: &mut Vec<SpellbookEntry>) -> bool {
        let Some(added) = self.last_added.take() else {
            return false;
        };
        let Some(index) = undo_add(entries, &added) else {
            return false;
        };
        if added.merged_alias.is_none() {
            self.row_removed(index);
        }
        if let Some(id) = added.suggestion {
            self.suggested
                .answer(id, hark_store::SuggestionStatus::Pending);
        }
        true
    }

    pub(super) fn remove_entry(&mut self, entries: &mut Vec<SpellbookEntry>, index: usize) {
        if self
            .last_added
            .as_ref()
            .is_some_and(|a| a.index(entries) == Some(index))
        {
            self.last_added = None;
        }
        entries.remove(index);
        self.row_removed(index);
    }

    /// Delete and Undo can both free an index for reuse. Keep editors on
    /// surviving rows attached to their original entry.
    fn row_removed(&mut self, index: usize) {
        if let Some((row, _)) = &mut self.edit {
            if *row == index {
                self.edit = None;
                self.edit_needs_focus = false;
            } else if *row > index {
                *row -= 1;
            }
        }
        if let Some(editor) = &mut self.aliases {
            if editor.row == index {
                self.aliases = None;
            } else if editor.row > index {
                editor.row -= 1;
            }
        }
        if self.book.anchor > index {
            self.book.anchor -= 1;
        }
    }

    pub(super) fn remove_alias(&mut self, entries: &mut [SpellbookEntry], index: usize, at: usize) {
        let removed = entries[index].aliases.remove(at);
        if self.last_added.as_ref().is_some_and(|added| {
            added.index(entries) == Some(index) && added.merged_alias.as_ref() == Some(&removed)
        }) {
            self.last_added = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::entry;
    use super::*;

    #[test]
    fn leaving_for_history_finishes_the_edit_once_without_another_widget_frame() {
        let mut page = SpellbookPage::new();
        let mut entries = vec![entry("Initial", &["heard"])];
        assert!(!page.begin_edit(&mut entries, 0));
        page.edit.as_mut().unwrap().1 = "  Renamed ".into();
        assert!(page.finish_edit(&mut entries));
        assert!(!page.finish_edit(&mut entries));
        page.prime_add("another".into());
        assert_eq!(entries, [entry("Renamed", &["heard"])]);
        assert!(page.edit.is_none() && !page.edit_needs_focus);
    }

    #[test]
    fn deleting_an_earlier_row_moves_both_editors_with_the_surviving_entry() {
        let mut page = SpellbookPage::new();
        let mut entries = vec![
            entry("First", &[]),
            entry("Second", &[]),
            entry("Third", &[]),
        ];
        page.edit = Some((1, "Renamed".into()));
        page.expand_aliases(Some(1));
        page.aliases.as_mut().unwrap().draft = "pending".into();
        page.remove_entry(&mut entries, 0);
        assert!(page.finish_edit(&mut entries));
        assert_eq!(entries, [entry("Renamed", &[]), entry("Third", &[])]);
        assert_eq!(page.expanded(), Some(0));
        assert_eq!(page.aliases.as_ref().unwrap().draft, "pending");
    }

    #[test]
    fn deleting_the_added_term_or_alias_disarms_undo_before_its_name_can_be_reused() {
        let mut page = SpellbookPage::new();
        let mut entries = vec![entry("First", &[])];
        page.add = "Second".into();
        assert!(page.submit_add(&mut entries));
        page.remove_entry(&mut entries, 1);
        page.edit = Some((0, "Second".into()));
        assert!(page.finish_edit(&mut entries));
        assert!(!page.undo_last(&mut entries));
        assert_eq!(entries, [entry("Second", &[])]);

        page.prime_add("heard".into());
        page.add = "Second".into();
        assert!(page.submit_add(&mut entries));
        page.remove_alias(&mut entries, 0, 0);
        entries[0].aliases.push("heard".into());
        assert!(!page.undo_last(&mut entries));
        assert_eq!(entries, [entry("Second", &["heard"])]);
    }
}
