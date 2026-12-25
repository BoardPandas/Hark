//! History handoffs, row edits and Undo, including focus changes in both views.

use super::*;
use egui::{Context, Event, Pos2};

impl SpellbookPage {
    pub(crate) fn with_pending_rename(index: usize, term: &str) -> Self {
        Self {
            edit: Some((index, term.into())),
            ..Self::default()
        }
    }
}

pub(super) fn entry(term: &str, aliases: &[&str]) -> SpellbookEntry {
    SpellbookEntry {
        term: term.to_string(),
        aliases: aliases.iter().map(|a| a.to_string()).collect(),
    }
}

#[test]
fn restart_waits_for_spellbook_edits_including_a_collapsed_alias() {
    let mut page = SpellbookPage::new();
    let mut entries = Vec::new();
    page.prime_add("Al Drazi".into());
    assert!(
        !page.has_unsaved_edits(&entries),
        "only a History suggestion"
    );
    page.add = "Eldrazi".into();
    assert!(page.has_unsaved_edits(&entries));
    assert!(page.submit_add(&mut entries));
    assert!(!page.has_unsaved_edits(&entries));
    page.edit = Some((0, "Eldrazi".into()));
    assert!(!page.has_unsaved_edits(&entries));
    page.edit = Some((0, "Eldrazi Token".into()));
    assert!(page.has_unsaved_edits(&entries));
    assert!(page.finish_edit(&mut entries));
    assert!(!page.has_unsaved_edits(&entries));
    page.expand_aliases(Some(0));
    page.aliases.as_mut().unwrap().draft = "another spelling".into();
    page.expand_aliases(None);
    assert!(page.has_unsaved_edits(&entries));
}

#[test]
fn saving_a_handoff_keeps_the_misheard_text_as_an_alias_and_asks_to_go_back() {
    let mut page = SpellbookPage::new();
    let mut entries = Vec::new();
    page.prime_add("Al Drazi".to_string());
    assert_eq!(
        page.add_alias, "Al Drazi",
        "the selection arrives as an alias"
    );
    assert!(page.add.is_empty(), "the term is for the user to type");
    assert!(page.add_needs_focus, "focus lands in the term field");

    page.add = "Eldrazi".to_string();
    assert!(page.submit_add(&mut entries));
    assert_eq!(entries, [entry("Eldrazi", &["Al Drazi"])]);
    assert_eq!(page.last_added(), Some("Eldrazi"));
    assert!(page.take_return_to_history());
    assert!(
        !page.take_return_to_history(),
        "asked for once, not every frame"
    );
    assert!(page.primed_from.is_none(), "the prefill does not linger");

    assert!(page.undo_last(&mut entries));
    assert!(entries.is_empty());
    assert_eq!(page.last_added(), None);
}

#[test]
fn cancelling_a_handoff_adds_nothing_and_asks_to_go_back() {
    let mut page = SpellbookPage::new();
    page.prime_add("Al Drazi".to_string());
    page.cancel_handoff();
    assert!(page.take_return_to_history());
    assert!(page.add.is_empty() && page.add_alias.is_empty());
    assert!(page.primed_from.is_none());
    assert_eq!(page.last_added(), None);
}

#[test]
fn a_plain_add_never_sends_the_user_to_history() {
    let mut page = SpellbookPage::new();
    let mut entries = Vec::new();
    page.add = "Deepgram".to_string();
    assert!(page.submit_add(&mut entries));
    assert!(!page.take_return_to_history());
}

#[test]
fn a_handoff_that_changes_nothing_stays_put() {
    // The alias is already there: nothing was added, so there is nothing to
    // report and no reason to move the user.
    let mut page = SpellbookPage::new();
    let mut entries = vec![entry("Eldrazi", &["Al Drazi"])];
    page.prime_add("al drazi".to_string());
    page.add = "Eldrazi".to_string();
    assert!(!page.submit_add(&mut entries));
    assert!(!page.take_return_to_history());
    assert_eq!(page.last_added(), None);
}

#[test]
fn undoing_a_handoff_into_an_existing_term_keeps_that_term() {
    let mut page = SpellbookPage::new();
    let mut entries = vec![entry("Eldrazi", &["El Drossy"])];
    page.prime_add("Al Drazi".to_string());
    page.add = "Eldrazi".to_string();
    assert!(page.submit_add(&mut entries));
    assert_eq!(entries[0].aliases, ["El Drossy", "Al Drazi"]);

    assert!(page.undo_last(&mut entries));
    assert_eq!(entries, [entry("Eldrazi", &["El Drossy"])]);
}

#[test]
fn undo_does_not_let_the_next_term_inherit_an_editor() {
    let mut page = SpellbookPage::new();
    let mut entries = vec![entry("First", &[])];
    page.add = "Second".into();
    assert!(page.submit_add(&mut entries));
    page.edit = Some((1, "Unfinished".into()));
    page.edit_needs_focus = true;
    page.expand_aliases(Some(1));
    page.aliases.as_mut().unwrap().draft = "another spelling".into();

    assert!(page.undo_last(&mut entries));
    assert!(page.edit.is_none() && !page.edit_needs_focus);
    assert!(page.aliases.is_none());
    page.add = "Replacement".into();
    assert!(page.submit_add(&mut entries));
    assert_eq!(entries[1], entry("Replacement", &[]));
}

#[test]
fn hidden_alias_is_never_submitted_or_merged() {
    for handoff in [false, true] {
        let mut page = SpellbookPage::new();
        let mut entries = vec![entry("First", &[])];
        if handoff {
            page.prime_add("there".into());
        } else {
            page.add_alias = "there".into();
        }
        page.add_advanced = false;
        page.add = "First".into();
        assert!(!page.submit_add(&mut entries));
        assert!(entries[0].aliases.is_empty());
        assert!(!page.take_return_to_history());

        page.add_alias = "here".into();
        page.add = "Second".into();
        assert!(page.submit_add(&mut entries));
        assert!(entries[1].aliases.is_empty() && page.add_alias.is_empty());
    }
}

fn context(view: BookView) -> Context {
    let ctx = Context::default();
    theme::apply(&ctx);
    if view == BookView::Book {
        ctx.data_mut(|d| d.insert_persisted(view_id(), "book".to_owned()));
    }
    ctx
}

fn draw(
    ctx: &Context,
    page: &mut SpellbookPage,
    entries: &mut Vec<SpellbookEntry>,
    events: Vec<Event>,
) -> (bool, Vec<(String, Pos2)>) {
    let mut changed = false;
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(1000.0, 700.0),
            )),
            events,
            ..Default::default()
        },
        |ui| changed |= page.show(ui, entries),
    );
    output.textures_delta.clear();
    let labels = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(t) => {
                Some((t.galley.text().to_owned(), t.pos + t.galley.size() / 2.0))
            }
            _ => None,
        })
        .collect();
    (changed, labels)
}

fn enter() -> Event {
    Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn undo_in_a_reused_alias_field_cannot_recover_a_deleted_rows_draft() {
    let ctx = context(BookView::List);
    let mut page = SpellbookPage::new();
    let mut entries = Vec::new();
    let open = |page: &mut SpellbookPage, entries: &mut Vec<SpellbookEntry>, term: &str| {
        page.add = term.into();
        assert!(page.submit_add(entries));
        page.expand_aliases(Some(0));
        draw(&ctx, page, entries, vec![]);
        let (_, labels) = draw(&ctx, page, entries, vec![]);
        let (_, pos) = labels
            .into_iter()
            .find(|(text, _)| text == "what Hark heard")
            .expect("blank alias field");
        let click = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(
            &ctx,
            page,
            entries,
            vec![Event::PointerMoved(pos), click(true), click(false)],
        );
        assert!(ctx.text_edit_focused());
    };
    open(&mut page, &mut entries, "First");
    draw(
        &ctx,
        &mut page,
        &mut entries,
        vec![Event::Text("unrelated".into())],
    );
    assert_eq!(page.aliases.as_ref().unwrap().draft, "unrelated");
    // Let egui create an undo point without waiting on the wall clock.
    ctx.run_ui(
        egui::RawInput {
            time: Some(ctx.input(|i| i.time + 2.0)),
            ..Default::default()
        },
        |ui| {
            page.show(ui, &mut entries);
        },
    )
    .drop_without_applying_deltas();
    assert!(page.undo_last(&mut entries));
    open(&mut page, &mut entries, "Second");
    let undo = Event::Key {
        key: Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    draw(&ctx, &mut page, &mut entries, vec![undo]);
    assert!(page.aliases.as_ref().unwrap().draft.is_empty());
}

#[test]
fn enter_on_a_blank_handoff_keeps_the_selection_for_the_next_attempt() {
    let ctx = context(BookView::List);
    let mut page = SpellbookPage::new();
    let mut entries = Vec::new();
    page.prime_add("Al Drazi".into());
    draw(&ctx, &mut page, &mut entries, vec![]);
    let (changed, _) = draw(
        &ctx,
        &mut page,
        &mut entries,
        vec![Event::Text("  ".into()), enter()],
    );
    assert!(!changed && entries.is_empty() && !page.take_return_to_history());
    assert_eq!(page.primed_from.as_deref(), Some("Al Drazi"));
    assert_eq!(page.add_alias, "Al Drazi");
    draw(&ctx, &mut page, &mut entries, vec![]);
    draw(
        &ctx,
        &mut page,
        &mut entries,
        vec![Event::Text("Eldrazi".into())],
    );
    assert!(draw(&ctx, &mut page, &mut entries, vec![enter()]).0);
    assert_eq!(entries, [entry("Eldrazi", &["Al Drazi"])]);
    assert!(page.take_return_to_history());
}

#[test]
fn clicking_an_earlier_term_commits_the_previous_edit_in_both_views() {
    for view in [BookView::List, BookView::Book] {
        let ctx = context(view);
        let mut page = SpellbookPage::new();
        let mut entries = vec![entry("First", &[]), entry("Second", &["heard"])];
        page.edit = Some((1, "Renamed".into()));
        page.edit_needs_focus = true;
        if view == BookView::Book {
            page.expand_aliases(Some(1));
        }
        draw(&ctx, &mut page, &mut entries, vec![]);
        let (_, labels) = draw(&ctx, &mut page, &mut entries, vec![]);
        let (_, pos) = labels
            .into_iter()
            .find(|(text, _)| match view {
                BookView::List => text == "First",
                BookView::Book => text.ends_with("Edit"),
            })
            .expect("first term's edit button");
        let press = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut changed = draw(
            &ctx,
            &mut page,
            &mut entries,
            vec![Event::PointerMoved(pos), press(true)],
        )
        .0;
        changed |= draw(&ctx, &mut page, &mut entries, vec![press(false)]).0;
        assert_eq!(page.edit, Some((0, "First".into())), "{view:?}");
        assert_eq!(entries[1], entry("Renamed", &["heard"]), "{view:?}");
        assert!(changed, "{view:?} must request persistence");
    }
}

#[test]
fn undo_tracks_a_rename_for_both_new_terms_and_alias_merges() {
    let ctx = context(BookView::List);
    for merged in [false, true] {
        let mut page = SpellbookPage::new();
        let mut entries = if merged {
            vec![entry("Initial", &["existing"])]
        } else {
            Vec::new()
        };
        page.prime_add("heard".into());
        page.add = "Initial".into();
        assert!(page.submit_add(&mut entries));
        assert!(page.take_return_to_history());
        page.edit = Some((0, "Renamed".into()));
        page.edit_needs_focus = true;
        draw(&ctx, &mut page, &mut entries, vec![]);
        assert!(draw(&ctx, &mut page, &mut entries, vec![enter()]).0);
        assert_eq!(page.last_added(), Some("Renamed"));
        assert!(page.undo_last(&mut entries));
        if merged {
            assert_eq!(entries, [entry("Renamed", &["existing"])]);
        } else {
            assert!(entries.is_empty());
        }
    }
}

#[test]
fn a_previous_open_row_does_not_pin_the_book_after_an_add() {
    let ctx = context(BookView::Book);
    let mut page = SpellbookPage::new();
    let mut entries: Vec<_> = (0..30).map(|i| entry(&format!("Term{i}"), &[])).collect();
    for heard in ["", "el drazzy"] {
        page.expand_aliases(Some(0));
        page.aliases.as_mut().unwrap().draft = "pending".into();
        if !heard.is_empty() {
            page.prime_add(heard.into());
        }
        page.add = "Eldrazi".into();
        assert!(page.submit_add(&mut entries));
        draw(&ctx, &mut page, &mut entries, vec![]);
        let (_, labels) = draw(&ctx, &mut page, &mut entries, vec![]);
        assert_eq!(page.book.anchor, 30);
        assert!(labels.iter().any(|(text, _)| text == "New"));
        page.expand_aliases(Some(0));
        assert_eq!(page.aliases.as_ref().unwrap().draft, "pending");
        page.expand_aliases(Some(1));
        assert!(page.aliases.as_ref().unwrap().draft.is_empty());
    }
}

#[test]
fn term_count_uses_the_singular_only_for_one_entry() {
    let ctx = context(BookView::List);
    let mut page = SpellbookPage::new();
    let mut entries = Vec::new();
    for label in ["1 term", "2 terms"] {
        entries.push(entry(label, &[]));
        draw(&ctx, &mut page, &mut entries, vec![]);
        let (_, labels) = draw(&ctx, &mut page, &mut entries, vec![]);
        assert!(labels
            .iter()
            .any(|(text, _)| text == &format!("{label} · saved automatically")));
    }
}
