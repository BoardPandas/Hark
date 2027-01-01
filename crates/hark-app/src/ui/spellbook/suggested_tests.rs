use super::super::tests::entry;
use super::*;
use crate::storage::tests::handle_in_memory;
use hark_store::NewSuggestion;
use std::time::{Duration, Instant};

fn suggestion(id: i64, heard: &str, term: &str) -> Suggestion {
    Suggestion {
        id,
        heard: heard.into(),
        term: term.into(),
        seen: 2,
    }
}

fn row(id: i64, heard: &str, term: &str, needs_alias: bool) -> Row {
    Row {
        suggestion: suggestion(id, heard, term),
        needs_alias,
    }
}

fn shown(rows: &[Row]) -> Vec<(i64, bool)> {
    rows.iter()
        .map(|r| (r.suggestion.id, r.needs_alias))
        .collect()
}

fn settings(toml: &str) -> Settings {
    Settings::from_toml(toml).unwrap()
}

#[test]
fn a_row_says_what_adding_takes_and_goes_once_the_spellbook_covers_it() {
    let pending = || {
        vec![
            suggestion(1, "Al Drazi", "Eldrazi"),
            suggestion(2, "madero", "Modero"),
        ]
    };
    assert_eq!(shown(&rows(pending(), &[], &[])), [(1, true), (2, false)]);
    let typed_meanwhile = [entry("Modero", &[])];
    assert_eq!(shown(&rows(pending(), &typed_meanwhile, &[])), [(1, true)]);
}

#[test]
fn an_answer_hides_its_row_before_storage_has_it_and_undo_brings_it_back() {
    use SuggestionStatus::{Accepted, Pending};
    let pending = || vec![suggestion(1, "madero", "Modero")];
    assert!(rows(pending(), &[], &[(1, Accepted)]).is_empty());
    assert_eq!(
        rows(pending(), &[], &[(1, Accepted), (1, Pending)]).len(),
        1
    );
}

#[test]
fn accepting_adds_the_alias_only_when_sound_cannot_reach_it() {
    let mut page = SpellbookPage::new();
    let mut entries = vec![entry("Old", &[])];
    page.edit = Some((0, "Renamed".into()));
    assert!(page.accept(&mut entries, &row(1, "Al Drazi", "Eldrazi", true)));
    assert!(page.accept(&mut entries, &row(2, "madero", "Modero", false)));
    assert_eq!(
        entries,
        [
            entry("Renamed", &[]),
            entry("Eldrazi", &["Al Drazi"]),
            entry("Modero", &[])
        ]
    );
    assert_eq!(page.last_added(), Some("Modero"));
    assert_eq!(
        page.suggested.answers,
        [
            (1, SuggestionStatus::Accepted),
            (2, SuggestionStatus::Accepted)
        ]
    );
}

#[test]
fn undoing_an_accepted_suggestion_offers_it_again() {
    let mut page = SpellbookPage::new();
    let mut entries = Vec::new();
    assert!(page.accept(&mut entries, &row(7, "Al Drazi", "Eldrazi", true)));
    assert!(page.undo_last(&mut entries));
    assert!(entries.is_empty());
    assert_eq!(
        page.suggested.answers.last(),
        Some(&(7, SuggestionStatus::Pending))
    );
    // A term the user typed has no suggestion to return.
    page.add = "Typed".into();
    assert!(page.submit_add(&mut entries));
    assert!(page.undo_last(&mut entries));
    assert_eq!(page.suggested.answers.len(), 2);
}

#[test]
fn an_answer_waits_until_the_spellbook_is_saved() {
    let ctx = egui::Context::default();
    let storage = handle_in_memory();
    let settings = settings("[history]\nsuggest_terms = true");
    let mut page = SpellbookPage::new();
    let mut entries = Vec::new();
    assert!(page.accept(&mut entries, &row(1, "madero", "Modero", false)));
    page.set_notice(Some("disk full".into()));
    page.tick_suggestions(&ctx, &settings, Some(&storage), &PipelineStatus::Idle);
    assert_eq!(page.suggested.answers.len(), 1);
    page.set_notice(None);
    page.tick_suggestions(&ctx, &settings, Some(&storage), &PipelineStatus::Idle);
    assert!(page.suggested.answers.is_empty());
}

#[test]
fn everyday_words_are_flagged_and_names_are_not() {
    for phrase in ["there", "the cloud", "cloud code"] {
        assert!(is_everyday(phrase), "{phrase}");
    }
    for phrase in ["Al Drazi", "the Modero", ""] {
        assert!(!is_everyday(phrase), "{phrase}");
    }
}

#[test]
fn each_missing_piece_is_named_with_the_way_to_fix_it() {
    let (text, _, section) = gate(&Settings::default()).unwrap();
    assert!(text.contains("dictation history") && section == Section::Privacy);
    let (text, _, section) = gate(&settings(
        "[history]\ncapture = false\nsuggest_terms = true",
    ))
    .unwrap();
    assert!(text.contains("which is off") && section == Section::Privacy);
    let deepgram = "[provider]\nkind = 'deepgram'\n[history]\nsuggest_terms = true";
    let (text, _, section) = gate(&settings(deepgram)).unwrap();
    assert!(text.contains("no text provider") && section == Section::Dictation);
    let openai = "[provider]\nkind = 'openai'\n[history]\nsuggest_terms = true";
    assert!(gate(&settings(openai)).is_none());
}

/// One frame of the section at the size of the smallest window, returning the
/// text it drew.
fn draw(
    ctx: &egui::Context,
    page: &mut SpellbookPage,
    settings: &mut Settings,
    storage: &StorageHandle,
) -> Vec<String> {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(520.0, 600.0),
            )),
            ..Default::default()
        },
        |ui| {
            page.show_suggestions(ui, settings, Some(storage));
        },
    );
    output.textures_delta.clear();
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_section_goes_from_an_offer_to_stored_rows_it_caps() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let storage = handle_in_memory();
    let mut page = SpellbookPage::new();
    let mut settings = settings("[provider]\nkind = 'openai'");
    let text = draw(&ctx, &mut page, &mut settings, &storage).join("|");
    assert!(text.contains("Set up suggestions"), "{text}");

    settings.history.suggest_terms = true;
    let text = draw(&ctx, &mut page, &mut settings, &storage).join("|");
    assert!(text.contains("Not checked yet"), "{text}");

    page.suggested.rows = (0..7)
        .map(|n| row(n, "cloud", &format!("Term{n}"), true))
        .collect();
    let text = draw(&ctx, &mut page, &mut settings, &storage).join("|");
    assert!(text.contains("Term4") && !text.contains("Term5"), "{text}");
    assert!(text.contains("2 more after these"), "{text}");
    assert!(text.contains("everyday words"), "{text}");
}

#[test]
fn saving_what_a_check_found_moves_the_generation_the_page_reads_by() {
    let storage = handle_in_memory();
    let before = storage.generation();
    storage.send(StorageCmd::Suggestions(SuggestionCmd::Save {
        found: vec![NewSuggestion {
            heard: "madero".into(),
            term: "Modero".into(),
            seen: 1,
        }],
        through_ms: 1,
    }));
    let deadline = Instant::now() + Duration::from_secs(10);
    while storage.generation() == before {
        assert!(Instant::now() < deadline, "the save never committed");
        std::thread::sleep(Duration::from_millis(5));
    }
}
