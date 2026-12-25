use super::*;
use crate::storage::meetings::MeetingCmd;
use crate::storage::search_tests::{wait_for, Gated};
use crate::storage::StorageCmd;
use hark_store::{MeetingSegment, NewMeeting, Store};

fn line(text: &str) -> MeetingSegment {
    MeetingSegment {
        start_ms: 0,
        end_ms: 1_000,
        channel: 0,
        speaker: None,
        text: text.to_string(),
    }
}

fn seed(store: &mut Store) {
    for (i, (title, text)) in [
        ("Standup", "the budget is late"),
        ("Planning", "nothing to report"),
        ("Budget review", "numbers"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("m{i}");
        store
            .create_meeting(&NewMeeting {
                id: id.clone(),
                started_ms: i as i64,
                trigger: "manual".to_string(),
                app_hint: None,
                stt_provider: "deepgram".to_string(),
            })
            .expect("meeting");
        store.set_meeting_title(&id, title).expect("title");
        store
            .append_meeting_segment(&id, &line(text))
            .expect("line");
    }
}

/// The list part of the page, as [`MeetingsPage::body`] runs it.
fn painted(page: &mut MeetingsPage, storage: &StorageHandle) -> Vec<String> {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let meetings = MeetingController::new(None, None);
    let mut output = ctx.run_ui(Default::default(), |ui| {
        page.refresh(storage);
        page.list_view(ui, &meetings);
    });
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

fn ids(page: &MeetingsPage) -> Vec<&str> {
    page.list.iter().map(|m| m.id.as_str()).collect()
}

fn settle(page: &mut MeetingsPage, storage: &StorageHandle) {
    wait_for(|| {
        page.refresh(storage);
        (!page.live.searching()).then_some(())
    });
}

#[test]
fn the_list_stays_and_never_claims_no_match_while_a_search_runs() {
    let gated = Gated::new(seed);
    let mut page = MeetingsPage::new();
    page.refresh(&gated.handle);
    page.search = "zz".to_string();
    let texts = painted(&mut page, &gated.handle);
    assert!(
        has(&texts, "Searching…") && has(&texts, "Planning"),
        "{texts:?}"
    );

    gated.gate.open();
    settle(&mut page, &gated.handle);
    let texts = painted(&mut page, &gated.handle);
    assert!(has(&texts, "No matches."), "{texts:?}");

    page.search = "budget".to_string();
    let texts = painted(&mut page, &gated.handle);
    assert!(has(&texts, "Searching…"), "{texts:?}");
    assert!(!has(&texts, "No matches."), "{texts:?}");
    settle(&mut page, &gated.handle);
    assert_eq!(ids(&page), ["m2", "m0"]);

    page.search = "zz".to_string();
    settle(&mut page, &gated.handle);
    page.search.clear();
    let texts = painted(&mut page, &gated.handle);
    assert!(has(&texts, "Planning"), "{texts:?}");
    assert!(!has(&texts, "No meetings yet."), "{texts:?}");
}

#[test]
fn live_lines_neither_starve_a_search_nor_leave_a_deleted_meeting_clickable() {
    let gated = Gated::new(seed);
    let mut page = MeetingsPage::new();
    page.refresh(&gated.handle);
    page.search = "budget".to_string();
    page.refresh(&gated.handle);
    for _ in 0..5 {
        gated.write(StorageCmd::Meeting(MeetingCmd::Segment {
            id: "m1".to_string(),
            segment: line("the Budget, again"),
        }));
        page.refresh(&gated.handle);
    }
    assert_eq!(
        ids(&page),
        ["m2", "m1", "m0"],
        "the old list stays meanwhile"
    );
    gated.write(StorageCmd::Meeting(MeetingCmd::Delete {
        id: "m0".to_string(),
        reply: std::sync::mpsc::channel().0,
    }));
    page.refresh(&gated.handle);
    assert_eq!(ids(&page), ["m2", "m1"], "deleted while the search runs");
    gated.gate.open();
    settle(&mut page, &gated.handle);
    assert_eq!(ids(&page), ["m2", "m1"], "m1 matches by its live lines");
}
