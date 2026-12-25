//! The real pump and encrypted SQLite writer, without a recorder or provider.
use super::*;
use crate::storage::insights_tests::{
    encrypted_worker, meeting_segment, start_meeting, wait_for_worker,
};
use crate::storage::StorageHandle;
use std::time::Duration;

const ID: &str = "test-meeting";

fn pump(storage: &StorageHandle) -> Sender<MeetingEvent> {
    let (events, rx) = mpsc::channel();
    // A hidden or closed UI must not be needed to relay a commit result.
    drop(spawn_pump(
        rx,
        egui::Context::default(),
        storage.sender(),
        Arc::new(AtomicU64::new(0)),
        mpsc::channel().0,
    ));
    events
}

fn segment(start_ms: u64, end_ms: u64) -> LiveSegment {
    LiveSegment {
        channel: 0,
        speaker: None,
        start_ms,
        end_ms,
        text: "replacement".into(),
    }
}

fn submit(
    events: &Sender<MeetingEvent>,
    make: impl FnOnce(Sender<Result<SaveOutcome, String>>) -> MeetingEvent,
) -> Result<SaveOutcome, String> {
    let (saved, done) = mpsc::channel();
    events.send(make(saved)).unwrap();
    let result = done
        .recv_timeout(Duration::from_secs(5))
        .expect("storage acknowledgement");
    assert!(matches!(
        done.recv_timeout(Duration::from_secs(5)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    result
}

#[test]
fn automatic_and_manual_replacements_report_rollback_and_preserve_the_saved_meeting() {
    let (dir, storage) = encrypted_worker(egui::Context::default());
    storage.send(start_meeting());
    storage.send(meeting_segment());
    storage.send(StorageCmd::Meeting(MeetingCmd::SetSpeakerName {
        id: ID.into(),
        key: "me".into(),
        name: "Speaker".into(),
    }));
    storage.send(StorageCmd::Meeting(MeetingCmd::TranscriptStatus {
        id: ID.into(),
        status: Some("pending".into()),
    }));
    wait_for_worker(&storage.sender());
    let db = rusqlite::Connection::open(dir.path().join("hark.db")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_replacement BEFORE INSERT ON meeting_segments
        BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;",
    )
    .unwrap();
    let events = pump(&storage);
    for rerun in [false, true] {
        let error = submit(&events, |saved| {
            let id = ID.into();
            let segments = vec![segment(0, 1_000)];
            if rerun {
                MeetingEvent::Reprocessed {
                    id,
                    segments,
                    allow_replace: true,
                    saved,
                }
            } else {
                MeetingEvent::Refined {
                    id,
                    segments,
                    saved,
                    check_coverage: false,
                }
            }
        })
        .unwrap_err();
        assert!(error.contains("could not be saved"));
        assert!(!error.contains("synthetic failure"));
        let prior = storage.reader().meeting(ID).unwrap().unwrap();
        assert_eq!(prior.segments[0].text, "Synthetic meeting segment");
        assert_eq!(prior.speakers[0].display_name, "Speaker");
        assert_eq!(prior.summary.transcript_status.as_deref(), Some("pending"));
        assert!(!prior.summary.refined);
    }
    db.execute_batch("DROP TRIGGER reject_replacement").unwrap();
    submit(&events, |saved| MeetingEvent::Reprocessed {
        id: ID.into(),
        segments: vec![segment(0, 1_000)],
        allow_replace: true,
        saved,
    })
    .unwrap();
    let committed = storage.reader().meeting(ID).unwrap().unwrap();
    assert_eq!(committed.segments[0].text, "replacement");
    assert!(committed.speakers.is_empty());
    assert!(committed.summary.refined);
}

#[test]
fn an_initial_upload_cannot_overwrite_a_retry_that_won_the_race() {
    let (_dir, storage) = encrypted_worker(egui::Context::default());
    storage.send(start_meeting());
    wait_for_worker(&storage.sender());
    let events = pump(&storage);
    let allow_replace = !storage
        .reader()
        .meeting(ID)
        .unwrap()
        .unwrap()
        .segments
        .is_empty();
    assert!(!allow_replace);
    let manual = |allow_replace| {
        submit(&events, |saved| MeetingEvent::Reprocessed {
            id: ID.into(),
            segments: vec![segment(0, 1_000)],
            allow_replace,
            saved,
        })
    };

    // The automatic retry commits after confirmation, before the manual save.
    let mut automatic = segment(0, 1_000);
    automatic.text = "scheduled result".into();
    assert_eq!(
        submit(&events, |saved| MeetingEvent::Refined {
            id: ID.into(),
            segments: vec![automatic],
            check_coverage: false,
            saved,
        }),
        Ok(SaveOutcome::Replaced)
    );
    storage.send(StorageCmd::Meeting(MeetingCmd::SetSpeakerName {
        id: ID.into(),
        key: "me".into(),
        name: "Speaker".into(),
    }));
    let error = manual(allow_replace).unwrap_err();
    assert!(error.contains("Re-run final pass"));
    let kept = storage.reader().meeting(ID).unwrap().unwrap();
    assert_eq!(kept.segments[0].text, "scheduled result");
    assert_eq!(kept.speakers[0].display_name, "Speaker");

    assert_eq!(manual(true), Ok(SaveOutcome::Replaced));
    let replaced = storage.reader().meeting(ID).unwrap().unwrap();
    assert_eq!(replaced.segments[0].text, "replacement");
    assert!(replaced.speakers.is_empty());
}

#[test]
fn an_initial_upload_can_still_save_the_first_transcript() {
    let (_dir, storage) = encrypted_worker(egui::Context::default());
    storage.send(start_meeting());
    let events = pump(&storage);
    assert_eq!(
        submit(&events, |saved| MeetingEvent::Reprocessed {
            id: ID.into(),
            segments: vec![segment(0, 1_000)],
            allow_replace: false,
            saved,
        }),
        Ok(SaveOutcome::Replaced)
    );
    let committed = storage.reader().meeting(ID).unwrap().unwrap();
    assert_eq!(committed.segments[0].text, "replacement");
}

#[test]
fn a_missing_or_unreadable_meeting_cannot_approve_a_replacement() {
    let (dir, storage) = encrypted_worker(egui::Context::default());
    let events = pump(&storage);
    let save = || {
        submit(&events, |saved| MeetingEvent::Refined {
            id: ID.into(),
            segments: vec![segment(0, 1_000)],
            saved,
            check_coverage: true,
        })
    };
    assert!(save().unwrap_err().contains("no longer available"));
    storage.send(start_meeting());
    storage.send(meeting_segment());
    wait_for_worker(&storage.sender());
    let db = rusqlite::Connection::open(dir.path().join("hark.db")).unwrap();
    db.execute_batch("ALTER TABLE meeting_segments RENAME TO unavailable_segments")
        .unwrap();
    assert!(save().unwrap_err().contains("could not be read"));
    db.execute_batch("ALTER TABLE unavailable_segments RENAME TO meeting_segments")
        .unwrap();
    let prior = storage.reader().meeting(ID).unwrap().unwrap();
    assert_eq!(prior.segments[0].text, "Synthetic meeting segment");
    assert!(!prior.summary.refined);
}

#[test]
fn recovered_gemini_pass_must_cover_both_windows_of_a_saved_line() {
    let (_dir, storage) = encrypted_worker(egui::Context::default());
    storage.send(start_meeting());
    storage.send(StorageCmd::Meeting(MeetingCmd::Segment {
        id: ID.into(),
        segment: MeetingSegment {
            start_ms: 298_000,
            end_ms: 302_000,
            channel: 0,
            speaker: None,
            text: "saved".into(),
        },
    }));
    let events = pump(&storage);
    let refine = |segments| {
        submit(&events, |saved| MeetingEvent::Refined {
            id: ID.into(),
            segments,
            saved,
            check_coverage: true,
        })
    };
    assert_eq!(
        refine(vec![segment(298_000, 300_000)]),
        Ok(SaveOutcome::Kept)
    );
    let previous = storage.reader().meeting(ID).unwrap().unwrap();
    assert_eq!(previous.segments[0].text, "saved");
    assert!(!previous.summary.refined);
    assert_eq!(
        refine(vec![segment(298_000, 300_000), segment(300_000, 302_000)]),
        Ok(SaveOutcome::Replaced)
    );
    let committed = storage.reader().meeting(ID).unwrap().unwrap();
    assert_eq!(committed.segments.len(), 2);
    assert!(committed.summary.refined);
}
