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
fn a_search_landing_between_press_and_release_cannot_open_the_replacement_card() {
    use egui::Event;
    let gated = Gated::new(seed);
    let mut page = MeetingsPage::new();
    page.refresh(&gated.handle);
    page.search = "budget".into();
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let meetings = MeetingController::new(None, None);
    let frame = |page: &mut MeetingsPage, events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                page.refresh(&gated.handle);
                page.list_view(ui, &meetings);
            },
        );
        out.textures_delta.clear();
        out.shapes
    };
    let pos = frame(&mut page, vec![])
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == "Planning" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("Planning is visible during the search");
    let press = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut page, vec![Event::PointerMoved(pos), press(true)]);
    assert_eq!(ids(&page), ["m2", "m1", "m0"]);
    gated.gate.open();
    settle(&mut page, &gated.handle);
    assert_eq!(ids(&page), ["m2", "m0"]);
    frame(&mut page, vec![press(false)]);
    assert_eq!(page.selected, None, "Standup inherited Planning's click");

    // The replacement can still be selected with its own click.
    frame(&mut page, vec![press(true)]);
    frame(&mut page, vec![press(false)]);
    assert_eq!(page.selected.as_deref(), Some("m0"));
}

#[test]
fn list_counts_apply_to_old_recordings_and_single_transcript_lines() {
    assert_eq!(processing_line(1), "Processing 1 meeting…");
    assert_eq!(processing_line(2), "Processing 2 meetings…");

    let gated = Gated::new(seed);
    let mut page = MeetingsPage::new();
    page.search = "budget".into();
    gated.gate.open();
    settle(&mut page, &gated.handle);
    assert_eq!(ids(&page), ["m2", "m0"]);
    let texts = painted(&mut page, &gated.handle);
    assert!(
        texts.iter().any(|line| line.ends_with(" · 1 line")),
        "{texts:?}"
    );
    let mut meeting = page.list.pop().unwrap();
    for count in [0, 2] {
        meeting.segment_count = count;
        assert!(meta_line(&meeting, &TimeZone::UTC, false, false)
            .ends_with(&format!(" · {count} lines")));
    }
}

#[test]
fn rearming_consent_shows_the_notice_and_announcement_again() {
    let mut page = MeetingsPage::new();
    let mut meetings = MeetingController::new(None, None);
    let mut settings = Settings::default();
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    for (enabled, acknowledged, visible) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
        (true, false, true),
    ] {
        settings.meeting.consent_reminder = enabled;
        settings.meeting.consent_acknowledged = acknowledged;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            page.show(ui, &mut meetings, &settings, None, None);
        });
        output.textures_delta.clear();
        for text in ["Before you record", "Copy an announcement line"] {
            assert_eq!(
                output.shapes.iter().any(|clipped| {
                    matches!(&clipped.shape, egui::Shape::Text(t) if t.galley.text() == text)
                }),
                visible,
                "{text}"
            );
        }
    }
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
