use super::*;
use crate::storage::search_tests::{dictation, wait_for, Gated};

fn painted(page: &mut HistoryPage, storage: &StorageHandle) -> Vec<String> {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    frame(&ctx, page, storage, vec![])
}

fn frame(
    ctx: &egui::Context,
    page: &mut HistoryPage,
    storage: &StorageHandle,
    events: Vec<egui::Event>,
) -> Vec<String> {
    paint_frame(ctx, page, storage, events)
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

fn paint_frame(
    ctx: &egui::Context,
    page: &mut HistoryPage,
    storage: &StorageHandle,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            events,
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
}

fn has(texts: &[String], needle: &str) -> bool {
    texts.iter().any(|t| t.contains(needle))
}

#[test]
fn the_search_hint_uses_the_platform_command_key() {
    use egui::os::OperatingSystem;
    let gated = Gated::new(|_| {});
    let mut page = HistoryPage::new();
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    for os in [
        OperatingSystem::Nix,
        OperatingSystem::Windows,
        OperatingSystem::Mac,
    ] {
        ctx.set_os(os);
        let texts = frame(&ctx, &mut page, &gated.handle, vec![]);
        if os == OperatingSystem::Mac {
            assert!(
                has(&texts, "Search dictations · Cmd+F") || has(&texts, "Search dictations · ⌘F")
            );
        } else {
            assert!(has(&texts, "Search dictations · Ctrl+F"));
        }
    }
}

#[test]
fn clear_confirmation_can_be_cancelled_even_without_visible_results() {
    let gated = Gated::new(seed);
    gated.gate.open();
    let mut page = HistoryPage::new();
    page.search = "zz".to_string();
    settle(&mut page, &gated.handle);
    assert_eq!((page.matching, page.total), (0, 151));
    for error in [None, Some("read failed".to_string())] {
        page.fetch_error = error;
        page.confirm_clear();
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        // The first pass sizes a new egui modal.
        frame(&ctx, &mut page, &gated.handle, vec![]);
        let texts = frame(&ctx, &mut page, &gated.handle, vec![]);
        assert!(has(&texts, "Clear history?") && has(&texts, "Delete all history entries"));
        let escape = egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        frame(&ctx, &mut page, &gated.handle, vec![escape]);
        assert!(
            page.confirm.is_none(),
            "cannot surface later when rows arrive"
        );
    }
}

#[test]
fn clear_confirmation_covers_writes_that_land_while_it_is_open() {
    let gated = Gated::new(seed);
    let mut page = HistoryPage::new();
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    page.refresh(&gated.handle);
    page.confirm_clear();
    frame(&ctx, &mut page, &gated.handle, vec![]);
    gated.write(StorageCmd::DeleteEntry(EntryKey::from(&page.entries[0])));
    let texts = frame(&ctx, &mut page, &gated.handle, vec![]);
    assert_eq!(page.total, 150);
    assert!(has(&texts, "Deletes all history entries from this device."));
    assert!(has(&texts, "Delete all history entries"));
    assert!(!has(&texts, "151 entries"));
}

fn first_delete(
    ctx: &egui::Context,
    page: &mut HistoryPage,
    storage: &StorageHandle,
) -> egui::Pos2 {
    paint_frame(ctx, page, storage, vec![])
        .shapes
        .iter()
        .find(
            |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == theme::icons::TRASH),
        )
        .expect("visible Delete button")
        .shape
        .visual_bounding_rect()
        .center()
}

fn pointer(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        },
    ]
}

// The writer processes this read after any Delete from the preceding frame.
fn recent(storage: &StorageHandle) -> Vec<String> {
    let (reply, rx) = std::sync::mpsc::channel();
    storage.send(StorageCmd::GetRecentEntries { reply });
    rx.recv()
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|entry| entry.final_text)
        .collect()
}

#[test]
fn a_search_result_cannot_inherit_a_delete_press() {
    let gated = Gated::new(|store| {
        store.record(&dictation(1_000, "alpha 0"), true).unwrap();
        store.record(&dictation(2_000, "Budget"), true).unwrap();
    });
    let mut page = HistoryPage::new();
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    page.refresh(&gated.handle);
    page.search = "alpha".to_string();
    let pos = first_delete(&ctx, &mut page, &gated.handle);
    assert!(page.live.searching());
    assert_eq!(finals(&page), ["Budget", "alpha 0"]);
    frame(&ctx, &mut page, &gated.handle, pointer(pos, true));
    gated.gate.open();
    settle(&mut page, &gated.handle);
    assert_eq!(finals(&page), ["alpha 0"]);
    frame(&ctx, &mut page, &gated.handle, pointer(pos, false));
    assert_eq!(recent(&gated.handle), ["Budget", "alpha 0"]);

    // A fresh click on the very same spot must still delete the intended row.
    assert_eq!(first_delete(&ctx, &mut page, &gated.handle), pos);
    frame(&ctx, &mut page, &gated.handle, pointer(pos, true));
    frame(&ctx, &mut page, &gated.handle, pointer(pos, false));
    assert_eq!(recent(&gated.handle), ["Budget"]);
}

#[test]
fn a_reused_sqlite_id_never_inherits_a_delete_press_or_expanded_state() {
    let mut gated = Gated::new(|store| {
        store.record(&dictation(1_000, "old"), true).unwrap();
    });
    let mut page = HistoryPage::new();
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    page.refresh(&gated.handle);
    let old = EntryKey::from(&page.entries[0]);
    page.expanded = Some(old);
    let pos = first_delete(&ctx, &mut page, &gated.handle);
    frame(&ctx, &mut page, &gated.handle, pointer(pos, true));
    gated.write(StorageCmd::ClearEntries);
    gated.store.record(&dictation(2_000, "new"), true).unwrap();
    frame(&ctx, &mut page, &gated.handle, pointer(pos, false));
    assert_eq!(page.entries[0].id, old.id);
    assert_ne!(page.entries[0].ts_ms, old.ts_ms);
    assert_eq!(page.expanded, None);
    assert_eq!(recent(&gated.handle), ["new"]);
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
    let newest = EntryKey::from(&page.entries[0]);
    page.expanded = Some(EntryKey::from(&page.entries[0]));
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
    let id = EntryKey::from(&gated.handle.reader().entries(None, 101, 0).expect("rows")[100]);
    gated.write(StorageCmd::DeleteEntry(id));
    gated.gate.open();
    settle(&mut page, &gated.handle);
    assert_eq!(finals(&page), ["budget again", "The Budget, revised"]);
    assert_eq!((page.matching, page.total), (2, 151));
}
