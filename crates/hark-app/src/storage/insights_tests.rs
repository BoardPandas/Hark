use super::*;
use hark_store::{MeetingSegment, NewMeeting};
use jiff::tz::TimeZone;

pub(crate) fn record_command(index: usize, max_entries: u32) -> StorageCmd {
    StorageCmd::Record {
        record: Box::new(DictationRecord {
            raw_text: format!("raw {index}"),
            final_text: format!("final {index}"),
            voice: "verbatim".into(),
            stt_provider: "local".into(),
            stt_model: "parakeet".into(),
            cleanup_model: None,
            invocation: None,
            audio_ms: 1_000,
            stt_ms: 100,
            cleanup_ms: None,
            total_ms: 200,
            spellbook_replacements: Some(2),
            foreground_app: Some("editor".into()),
        }),
        capture: true,
        retention: Retention {
            max_entries,
            max_age_days: 90,
        },
    }
}

pub(crate) fn encrypted_worker(ctx: egui::Context) -> (tempfile::TempDir, StorageHandle) {
    let dir = tempfile::tempdir().expect("tempdir");
    let keys = hark_crypto::StorageKeys::from_master(
        &hark_crypto::MasterKey::generate().expect("key"),
        &[],
    )
    .expect("keys");
    let handle = spawn(&dir.path().join("hark.db"), &keys, ctx).expect("worker");
    (dir, handle)
}

pub(crate) fn start_meeting() -> StorageCmd {
    StorageCmd::Meeting(meetings::MeetingCmd::Started(NewMeeting {
        id: "test-meeting".into(),
        started_ms: unix_now_ms(),
        trigger: "manual".into(),
        app_hint: None,
        stt_provider: "test".into(),
    }))
}

pub(crate) fn meeting_segment() -> StorageCmd {
    StorageCmd::Meeting(meetings::MeetingCmd::Segment {
        id: "test-meeting".into(),
        segment: MeetingSegment {
            start_ms: 0,
            end_ms: 1_000,
            channel: 0,
            speaker: None,
            text: "Synthetic meeting segment".into(),
        },
    })
}

pub(crate) fn wait_for_worker(worker: &Sender<StorageCmd>) -> Vec<Entry> {
    // A read reply is a FIFO barrier for prior commands on this sender.
    let (reply, received) = mpsc::channel();
    worker
        .send(StorageCmd::GetRecentEntries { reply })
        .expect("queued barrier");
    received
        .recv_timeout(Duration::from_secs(5))
        .expect("worker answered")
        .expect("query")
}

impl StorageHandle {
    /// Let the UI test count the commands it queues, then forward them to the
    /// real worker. The test's synchronization reads use the original sender.
    pub(crate) fn intercept_commands(&mut self) -> (Sender<StorageCmd>, Receiver<StorageCmd>) {
        let (tx, rx) = mpsc::channel();
        (self.tx.replace(tx).expect("worker sender"), rx)
    }
}

#[test]
fn worker_queries_deliver_real_rows_without_incrementing_write_generation() {
    let (_dir, handle) = encrypted_worker(egui::Context::default());
    for index in 0..5 {
        handle.send(record_command(index, 100));
    }
    let rows = wait_for_worker(&handle.sender());
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].final_text, "final 4");
    assert_eq!(rows[2].final_text, "final 2");
    let (tx, rx) = mpsc::channel();
    handle.send(StorageCmd::GetInsights {
        request: InsightsRequest {
            days: 7,
            now_ms: unix_now_ms(),
            time_zone: TimeZone::UTC,
            analyze_text: false,
        },
        reply: tx,
    });
    let result = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("worker answered")
        .expect("query");
    assert_eq!(result.period.dictations, 5);
    assert_eq!(result.period.corrections, 10);
    assert_eq!(result.apps[0].label, "editor");
    assert!(result.patterns.is_none());
    assert_eq!(
        handle.generation(),
        5,
        "read replies cannot trigger a reload loop"
    );
    assert_eq!(handle.dictation_generation(), 5);
}

#[test]
fn committed_dictation_with_failed_prune_refreshes_on_next_successful_write() {
    let (dir, handle) = encrypted_worker(egui::Context::default());
    let worker = handle.sender();
    worker.send(start_meeting()).unwrap();
    worker.send(record_command(0, 100)).unwrap();
    assert_eq!(wait_for_worker(&worker).len(), 1);
    assert_eq!((handle.generation(), handle.dictation_generation()), (2, 1));

    let fixture = rusqlite::Connection::open(dir.path().join("hark.db")).unwrap();
    fixture
        .execute_batch(
            "CREATE TRIGGER fail_prune BEFORE DELETE ON entries
         BEGIN SELECT RAISE(ABORT, 'test prune failure'); END;",
        )
        .unwrap();
    worker.send(record_command(1, 1)).unwrap();
    // The INSERT committed before the failing prune could remove the older row.
    assert_eq!(wait_for_worker(&worker).len(), 2);
    assert_eq!((handle.generation(), handle.dictation_generation()), (2, 1));

    worker
        .send(StorageCmd::DeleteEntry(EntryKey {
            id: i64::MAX,
            ts_ms: 0,
        }))
        .unwrap();
    wait_for_worker(&worker);
    assert_eq!((handle.generation(), handle.dictation_generation()), (2, 1));

    worker.send(meeting_segment()).unwrap();
    wait_for_worker(&worker);
    assert_eq!((handle.generation(), handle.dictation_generation()), (3, 2));

    fixture
        .execute_batch(
            "CREATE TRIGGER fail_record BEFORE INSERT ON entries
             BEGIN SELECT RAISE(ABORT, 'test record failure'); END;",
        )
        .unwrap();
    worker.send(record_command(2, 1)).unwrap();
    assert_eq!(wait_for_worker(&worker).len(), 2);
    assert_eq!((handle.generation(), handle.dictation_generation()), (3, 2));

    worker.send(meeting_segment()).unwrap();
    wait_for_worker(&worker);
    assert_eq!((handle.generation(), handle.dictation_generation()), (4, 2));
}

#[test]
fn invalid_insights_request_replies_with_error_and_worker_keeps_running() {
    let mut store = Store::open_in_memory().expect("store");
    let (tx, rx) = mpsc::channel();
    let changed = apply(
        &mut store,
        Path::new("unused"),
        StorageCmd::GetInsights {
            request: InsightsRequest {
                days: 0,
                now_ms: unix_now_ms(),
                time_zone: TimeZone::UTC,
                analyze_text: false,
            },
            reply: tx,
        },
    )
    .expect("query command is handled");
    assert!(!changed);
    assert!(rx.try_recv().expect("error reply").is_err());
    assert!(apply(&mut store, Path::new("unused"), record_command(0, 100)).expect("next record"));
}
