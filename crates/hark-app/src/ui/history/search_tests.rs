use super::*;
use crate::storage::search_tests::{dictation, wait_for, Gated};

fn painted(page: &mut HistoryPage, storage: &StorageHandle) -> Vec<String> {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(1000.0, 760.0),
            )),
            ..Default::default()
        },
        |ui| {
            page.show(ui, Some(storage), None, "F9", None);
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

fn has(texts: &[String], needle: &str) -> bool {
    texts.iter().any(|t| t.contains(needle))
}

fn settle(page: &mut HistoryPage, storage: &StorageHandle) {
    wait_for(|| {
        page.refresh(storage);
        (!page.live.searching()).then_some(())
    });
}

fn finals(page: &HistoryPage) -> Vec<&str> {
    page.entries.iter().map(|e| e.final_text.as_str()).collect()
}

/// 150 "alpha" rows and one "budget" row, all recent.
fn seed(store: &mut hark_store::Store) {
    let now = jiff::Timestamp::now().as_millisecond();
    for i in 0..150 {
        store
            .record(&dictation(now - 1_000 - i, &format!("alpha {i}")), true)
            .expect("seed");
    }
    store
        .record(&dictation(now, "The Budget, revised"), true)
        .expect("seed");
}

#[test]
fn the_list_stays_and_never_claims_no_match_while_a_search_runs() {
    let gated = Gated::new(seed);
    let mut page = HistoryPage::new();
    page.refresh(&gated.handle);
    assert_eq!(
        (page.entries.len(), page.matching, page.total),
        (100, 151, 151)
    );

    // Gate shut, so this returning at all shows the frame does not wait.
    page.search = "zz".to_string();
    let texts = painted(&mut page, &gated.handle);
    assert!(
        has(&texts, "Searching…") && has(&texts, "Budget"),
        "{texts:?}"
    );
    assert!(!has(&texts, "No matches"), "{texts:?}");

    gated.gate.open();
    settle(&mut page, &gated.handle);
    let texts = painted(&mut page, &gated.handle);
    assert!(has(&texts, "No matches for \"zz\"."), "{texts:?}");

    // From a miss, the next search has no rows to keep on screen, and this
    // frame is painted before any answer can have been collected.
    page.search = "budget".to_string();
    let texts = painted(&mut page, &gated.handle);
    assert!(has(&texts, "Searching…"), "{texts:?}");
    assert!(!has(&texts, "No matches"), "{texts:?}");

    // Clearing the box needs no search.
    page.search.clear();
    let texts = painted(&mut page, &gated.handle);
    assert!(has(&texts, "151 dictations"), "{texts:?}");
    assert!(!page.live.searching());
}

#[test]
fn a_search_pages_counts_and_matches_like_the_store() {
    let gated = Gated::new(seed);
    gated.gate.open();
    let mut page = HistoryPage::new();
    for query in ["ALPHA", " alpha 1", "budget, rev", "%", "zz"] {
        page.search = query.to_string();
        page.pages = 1;
        settle(&mut page, &gated.handle);
        let reader = gated.handle.reader();
        let want = reader.entries(Some(query), 100, 0).expect("entries");
        assert!(page
            .entries
            .iter()
            .map(|e| e.id)
            .eq(want.iter().map(|e| e.id)));
        assert_eq!(
            page.matching,
            reader.entry_count(Some(query)).expect("count")
        );
        assert_eq!(page.total, 151);
    }
    page.search = "alpha".to_string();
    settle(&mut page, &gated.handle);
    assert_eq!((page.entries.len(), page.matching), (100, 150));
    page.pages = 2;
    settle(&mut page, &gated.handle);
    assert_eq!((page.entries.len(), page.matching), (150, 150));
}

#[test]
fn a_deleted_row_leaves_at_once_even_while_a_search_runs() {
    let gated = Gated::new(seed);
    let mut page = HistoryPage::new();
    page.refresh(&gated.handle);
    let newest = page.entries[0].id;
    page.expanded = Some(newest);
    page.search = "zz".to_string();
    page.refresh(&gated.handle);
    gated.write(StorageCmd::DeleteEntry(newest));
    page.refresh(&gated.handle);
    assert!(page.live.searching(), "the write must not drop the search");
    assert_eq!(finals(&page)[0], "alpha 0");
    assert_eq!((page.expanded, page.matching, page.total), (None, 150, 150));

    gated.write(StorageCmd::ClearEntries);
    page.refresh(&gated.handle);
    assert_eq!((page.entries.len(), page.matching, page.total), (0, 0, 0));
}

#[test]
fn a_write_during_a_search_is_searched_too() {
    let mut gated = Gated::new(seed);
    let mut page = HistoryPage::new();
    page.search = "budget".to_string();
    page.refresh(&gated.handle);
    let now = jiff::Timestamp::now().as_millisecond();
    gated
        .store
        .record(&dictation(now + 5, "budget again"), true)
        .expect("record");
    let id = gated.handle.reader().entries(None, 101, 0).expect("rows")[100].id;
    gated.write(StorageCmd::DeleteEntry(id));
    gated.gate.open();
    settle(&mut page, &gated.handle);
    assert_eq!(finals(&page), ["budget again", "The Budget, revised"]);
    assert_eq!((page.matching, page.total), (2, 151));
}
