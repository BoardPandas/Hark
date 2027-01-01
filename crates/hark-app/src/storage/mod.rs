//! The storage worker thread (spec §3.2/§3.3): consumes commands off a
//! channel, owns the writer `Store`, prunes after each insert, and wakes the
//! UI (`request_repaint` + generation counters) after each successful write.
//! DB writes happen strictly after injection by construction: the only source of
//! `Record` commands is the pipeline's post-inject `Injected` event.
//!
//! The UI thread owns the reader `Store` (paged history queries, stats), and
//! searches run on their own thread and connection (`search.rs`); all
//! mutations funnel through this thread so there is exactly one writer.
//! Meeting writes (`meetings.rs`) run here too, including the audio storage
//! cap, so database rows and meeting folders change on one thread.

pub mod access;
mod commits;
#[cfg(test)]
pub(crate) mod insights_tests;
pub mod meetings;
pub mod search;
#[cfg(test)]
pub(crate) mod search_tests;
pub mod suggestions;

use hark_config::Settings;
use hark_pipeline::DictationRecord;
use hark_store::{Entry, Insights, InsightsRequest, NewDictation, Retention, Store, StoreError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// How long shutdown waits for the last senders to hang up.
///
/// Normally they are all gone within microseconds of the pipeline stopping, and
/// the queue drains in milliseconds. The exception is a pipeline worker that
/// shutdown abandoned mid-dictation: it keeps the event pump, and so the pump's
/// sender, alive until its request returns. That dictation is being abandoned
/// anyway, so there is nothing of it to wait for.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

/// SQLite may reuse an id after deletion. Match the store's entry_exists
/// identity from the initial pointer press through the queued deletion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EntryKey {
    pub id: i64,
    pub ts_ms: i64,
}

impl From<&Entry> for EntryKey {
    fn from(entry: &Entry) -> Self {
        Self {
            id: entry.id,
            ts_ms: entry.ts_ms,
        }
    }
}

/// What the worker executes. `Record` carries the policy that was active
/// when its pipeline started (settings changes restart the pipeline, so the
/// policy travels with the run instead of racing a shared cell).
pub enum StorageCmd {
    /// Persist one completed dictation, then prune.
    Record {
        record: Box<DictationRecord>,
        capture: bool,
        retention: Retention,
    },
    /// Persist a dictation that never reached the cursor (the paste failed, or
    /// it was recovered from a held clip) as a flagged History row, then prune.
    /// Only ever sent when history capture is on, so it carries no `capture`
    /// flag: with capture off nothing is stored. Never ticks a stats counter;
    /// see `hark_store::Store::record`.
    RecordUndelivered {
        record: Box<DictationRecord>,
        retention: Retention,
    },
    /// Re-apply retention now. Sent on every pipeline start so a lowered cap
    /// takes effect at save/startup, not at the next dictation.
    Prune(Retention),
    /// History panel: delete one entry.
    DeleteEntry(EntryKey),
    /// History panel "Clear all": entries only, stats untouched.
    ClearEntries,
    /// Stats panel "Reset stats": counters and numeric events; entries untouched.
    ResetStats,
    /// Bounded numeric aggregation and optional local text analysis.
    GetInsights {
        request: InsightsRequest,
        reply: Sender<Result<Insights, String>>,
    },
    /// Home's fixed-size history preview, read on the storage worker.
    GetRecentEntries {
        reply: Sender<Result<Vec<Entry>, String>>,
    },
    /// Meeting rows, segments, notes, and meeting audio on disk.
    Meeting(meetings::MeetingCmd),
    /// Spellbook terms proposed from history.
    Suggestions(suggestions::SuggestionCmd),
    /// A UI edit needs a commit receipt before an update can close its editor.
    Edit {
        cmd: meetings::MeetingCmd,
        reply: Sender<Option<&'static str>>,
    },
}

/// The dictation-record half of the policy, cloned into the event pump at
/// pipeline start.
#[derive(Clone, Copy)]
pub struct RecordPolicy {
    pub capture: bool,
    pub retention: Retention,
}

pub fn record_policy(settings: &Settings) -> RecordPolicy {
    RecordPolicy {
        capture: settings.history.capture,
        retention: retention(settings),
    }
}

pub fn retention(settings: &Settings) -> Retention {
    Retention {
        max_entries: settings.history.max_entries,
        max_age_days: settings.history.max_age_days,
    }
}

/// UI-side handle: the command sender, the reader connection for queries,
/// and the write generations pages key their caches on.
pub struct StorageHandle {
    tx: Option<Sender<StorageCmd>>,
    reader: Store,
    search: search::Search,
    audio_key: Option<hark_crypto::AudioKey>,
    generations: Arc<Generations>,
    worker: Option<JoinHandle<()>>,
    /// Sends once after the queue drains and the writer closes. An update
    /// takes the receiver to await this confirmation after the UI has gone.
    worker_done: Option<Receiver<DrainResult>>,
    edits: commits::Receipts,
}

pub type DrainResult = Result<(), &'static str>;

#[derive(Default)]
struct Generations {
    all: AtomicU64,
    dictation: AtomicU64,
    draining: AtomicBool,
}

impl StorageHandle {
    pub fn take_drain_confirmation(&mut self) -> Option<Receiver<DrainResult>> {
        self.generations.draining.store(true, Ordering::Release);
        self.worker_done.take()
    }

    pub fn restart_blocker(&mut self) -> Option<&'static str> {
        self.edits.poll()
    }

    /// A sender clone for the event pump (`PipelineController`).
    pub fn sender(&self) -> Sender<StorageCmd> {
        self.tx.clone().expect("sender present until drop")
    }

    /// Queue a command. A send can only fail after the worker exited, which
    /// only happens at shutdown; nothing useful is left to do then.
    pub fn send(&self, cmd: StorageCmd) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(self.edits.track(cmd));
        }
    }

    /// Bumped after every successful write; pages re-query when it moves.
    pub fn generation(&self) -> u64 {
        self.generations.all.load(Ordering::Acquire)
    }

    /// Home and Insights only read dictation History and stats.
    pub fn dictation_generation(&self) -> u64 {
        self.generations.dictation.load(Ordering::Acquire)
    }

    /// The UI thread's read-only connection (WAL: sees committed writes).
    pub fn reader(&self) -> &Store {
        &self.reader
    }

    /// The search thread: every query that has text to match goes here, never
    /// to `reader`, because it decrypts the whole table.
    pub fn search(&self) -> &search::Search {
        &self.search
    }

    /// The 256-bit key for meeting audio files on disk (`HARKENC1`).
    pub fn audio_key(&self) -> Option<&hark_crypto::AudioKey> {
        self.audio_key.as_ref()
    }
}

impl Drop for StorageHandle {
    /// Disconnect and join so pending writes commit before the process
    /// exits. `HarkApp` declares the pipeline before this handle, so the pump
    /// (which holds a sender clone) has normally finished by the time this
    /// runs and the worker's `recv` loop ends as soon as the queue drains —
    /// including the pump's final `Record`, which is why this waits for every
    /// sender rather than sending an explicit stop that could overtake it.
    /// Bounded by [`SHUTDOWN_GRACE`] for the one case where the pump outlives
    /// the pipeline.
    fn drop(&mut self) {
        self.tx.take();
        if let (Some(worker), Some(done)) = (self.worker.take(), self.worker_done.take()) {
            match done.recv_timeout(SHUTDOWN_GRACE) {
                Err(mpsc::RecvTimeoutError::Timeout) => log::warn!(
                    "storage: a sender is still open after {} ms (an abandoned dictation); \
                     not waiting for it",
                    SHUTDOWN_GRACE.as_millis()
                ),
                _ => {
                    let _ = worker.join();
                }
            }
        }
    }
}

/// Open the writer and reader connections (migrating any legacy plaintext DB
/// and applying pending migrations) and start the storage and search threads.
/// The search thread opens its own connection at the first search. `ctx` is the
/// sanctioned cross-thread wake-up: a repaint after each write refreshes the
/// history panel while the app sits idle.
pub fn spawn(
    db_path: &Path,
    keys: &hark_crypto::StorageKeys,
    ctx: egui::Context,
) -> Result<StorageHandle, StoreError> {
    // Meeting audio lives beside the database: <data_dir>/meetings/<id>/.
    let meetings_dir = db_path.with_file_name("meetings");
    let (search_path, search_keys) = (db_path.to_path_buf(), keys.store().clone());
    Ok(start(
        Store::open_encrypted(db_path, keys.store())?,
        Store::open_encrypted(db_path, keys.store())?,
        Box::new(move || Store::open_encrypted(&search_path, &search_keys)),
        Some(keys.audio().clone()),
        meetings_dir,
        ctx,
    ))
}

/// Start the threads over two open connections and a way to open the search
/// thread's (the seam tests drive with in-memory stores).
fn start(
    writer: Store,
    reader: Store,
    open_search: search::Open,
    audio_key: Option<hark_crypto::AudioKey>,
    meetings_dir: PathBuf,
    ctx: egui::Context,
) -> StorageHandle {
    let (tx, rx) = mpsc::channel();
    let generations = Arc::new(Generations::default());
    let worker_generations = Arc::clone(&generations);
    let (done_tx, worker_done) = mpsc::channel();
    let search = search::Search::start(open_search, ctx.clone());
    let worker = std::thread::Builder::new()
        .name("hark-storage".to_string())
        .spawn(move || {
            let result = worker_loop(writer, rx, worker_generations, &meetings_dir, ctx);
            let _ = done_tx.send(result);
        })
        .expect("spawning the storage thread cannot fail");
    StorageHandle {
        tx: Some(tx),
        reader,
        search,
        audio_key,
        generations,
        worker: Some(worker),
        worker_done: Some(worker_done),
        edits: commits::Receipts::default(),
    }
}

fn worker_loop(
    mut store: Store,
    rx: Receiver<StorageCmd>,
    generations: Arc<Generations>,
    meetings_dir: &Path,
    ctx: egui::Context,
) -> DrainResult {
    let mut dictation_awaits_refresh = false;
    let mut commits = commits::Writes::default();
    while let Ok(cmd) = rx.recv() {
        let (affects_dictation, wakes_on_reply) = match &cmd {
            StorageCmd::Record { .. }
            | StorageCmd::RecordUndelivered { .. }
            | StorageCmd::Prune(_)
            | StorageCmd::DeleteEntry(_)
            | StorageCmd::ClearEntries
            | StorageCmd::ResetStats => (true, false),
            StorageCmd::GetInsights { .. }
            | StorageCmd::GetRecentEntries { .. }
            | StorageCmd::Edit { .. }
            | StorageCmd::Meeting(meetings::MeetingCmd::AssignSpeaker { .. })
            | StorageCmd::Meeting(meetings::MeetingCmd::Recover { .. })
            | StorageCmd::Meeting(meetings::MeetingCmd::MeasureAudio { .. })
            | StorageCmd::Meeting(meetings::MeetingCmd::DeleteAllAudio { .. })
            | StorageCmd::Meeting(meetings::MeetingCmd::EnforceCap { .. })
            | StorageCmd::Meeting(meetings::MeetingCmd::Delete { .. }) => (false, true),
            StorageCmd::Meeting(_) | StorageCmd::Suggestions(_) => (false, false),
        };
        let edit = commits::Edit::from_command(&cmd);
        let result = apply(&mut store, meetings_dir, cmd);
        commits.observe(edit, &result, generations.draining.load(Ordering::Acquire));
        let changed = match result {
            Ok(changed) => changed,
            // Log labels and causes only; a failed history write must never
            // disturb dictation (the hot path finished before this ran).
            Err(error) => {
                let error = match error {
                    WriteError::Store(error) => error,
                    WriteError::PruneAfterRecord(error) => {
                        // The record committed. Refresh it when the next successful
                        // write would have invalidated the shared cache key.
                        dictation_awaits_refresh = true;
                        error
                    }
                };
                log::error!("storage write failed: {error}");
                false
            }
        };
        if changed {
            if affects_dictation || dictation_awaits_refresh {
                generations.dictation.fetch_add(1, Ordering::Release);
                dictation_awaits_refresh = false;
            }
            generations.all.fetch_add(1, Ordering::Release);
        }
        // A failed speaker move still has a reply waiting for the UI.
        if changed || wakes_on_reply {
            crate::app::wake_ui(&ctx);
        }
    }
    commits.drain_result()
}

#[derive(Debug)]
enum WriteError {
    Store(StoreError),
    PruneAfterRecord(StoreError),
}

impl From<StoreError> for WriteError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// Execute one command; `Ok(true)` when the database changed (the seam the
/// tests drive without a thread or an egui context).
fn apply(store: &mut Store, meetings_dir: &Path, cmd: StorageCmd) -> Result<bool, WriteError> {
    match cmd {
        StorageCmd::Record {
            record,
            capture,
            retention,
        } => {
            let now_ms = unix_now_ms();
            store.record(&new_dictation(*record, now_ms, true), capture)?;
            store
                .prune(retention, now_ms)
                .map_err(WriteError::PruneAfterRecord)?;
            Ok(true)
        }
        StorageCmd::RecordUndelivered { record, retention } => {
            let now_ms = unix_now_ms();
            store.record(&new_dictation(*record, now_ms, false), true)?;
            store
                .prune(retention, now_ms)
                .map_err(WriteError::PruneAfterRecord)?;
            Ok(true)
        }
        StorageCmd::Prune(retention) => Ok(store.prune(retention, unix_now_ms())? > 0),
        StorageCmd::DeleteEntry(key) => {
            // Both calls run on the only writer, without dequeuing other commands.
            Ok(store.entry_exists(key.id, key.ts_ms)? && store.delete_entry(key.id)?)
        }
        StorageCmd::ClearEntries => Ok(store.clear_entries()? > 0),
        StorageCmd::ResetStats => {
            store.reset_stats(unix_now_ms())?;
            Ok(true)
        }
        StorageCmd::GetInsights { request, reply } => {
            let result = store.insights(&request).map_err(|error| error.to_string());
            let _ = reply.send(result);
            Ok(false)
        }
        StorageCmd::GetRecentEntries { reply } => {
            let result = store.entries(None, 3, 0).map_err(|error| error.to_string());
            let _ = reply.send(result);
            Ok(false)
        }
        StorageCmd::Meeting(cmd) | StorageCmd::Edit { cmd, .. } => {
            Ok(meetings::apply(store, meetings_dir, cmd)?)
        }
        StorageCmd::Suggestions(cmd) => Ok(suggestions::apply(store, cmd, unix_now_ms())?),
    }
}

/// Stamp the record with the wall clock at persist time (ms precision; the
/// hot path does not carry a timestamp and the write runs right after it).
fn new_dictation(r: DictationRecord, ts_ms: i64, delivered: bool) -> NewDictation {
    NewDictation {
        ts_ms,
        raw_text: r.raw_text,
        final_text: r.final_text,
        voice: r.voice,
        stt_provider: r.stt_provider,
        stt_model: r.stt_model,
        cleanup_model: r.cleanup_model,
        invocation: r.invocation,
        audio_ms: r.audio_ms as i64,
        stt_ms: r.stt_ms as i64,
        cleanup_ms: r.cleanup_ms.map(|v| v as i64),
        total_ms: r.total_ms as i64,
        spellbook_replacements: r
            .spellbook_replacements
            .map(|count| count.min(i64::MAX as u64) as i64),
        foreground_app: r.foreground_app,
        delivered,
    }
}

fn unix_now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A meetings folder that never exists: these tests write no meetings.
    fn no_meetings() -> &'static Path {
        Path::new("no-such-meetings-dir")
    }

    fn record() -> Box<DictationRecord> {
        Box::new(DictationRecord {
            raw_text: "raw words".to_string(),
            final_text: "three final words".to_string(),
            voice: "clean".to_string(),
            stt_provider: "deepgram".to_string(),
            stt_model: "nova-3".to_string(),
            cleanup_model: Some("gpt-5-nano".to_string()),
            invocation: None,
            audio_ms: 1_500,
            stt_ms: 400,
            cleanup_ms: Some(300),
            total_ms: 800,
            spellbook_replacements: Some(0),
            foreground_app: None,
        })
    }

    fn record_cmd(capture: bool, retention: Retention) -> StorageCmd {
        StorageCmd::Record {
            record: record(),
            capture,
            retention,
        }
    }

    const KEEP_ALL: Retention = Retention {
        max_entries: 1_000,
        max_age_days: 90,
    };

    pub(crate) fn handle_in_memory() -> StorageHandle {
        start(
            Store::open_in_memory().expect("writer"),
            Store::open_in_memory().expect("reader"),
            Box::new(Store::open_in_memory),
            None,
            no_meetings().to_path_buf(),
            egui::Context::default(),
        )
    }

    #[test]
    fn missing_and_failed_speaker_moves_wake_root_without_invalidating_caches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hark.db");
        let mut store = Store::open(&path).unwrap();
        apply(&mut store, dir.path(), insights_tests::start_meeting()).unwrap();
        apply(&mut store, dir.path(), insights_tests::meeting_segment()).unwrap();
        let line = store.meeting("test-meeting").unwrap().unwrap().segments[0].id;
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER fail_move BEFORE UPDATE ON meeting_segments
             BEGIN SELECT RAISE(ABORT, 'test move failure'); END;",
            )
            .unwrap();

        let (tx, rx) = mpsc::channel();
        let (reply, answers) = mpsc::channel();
        for segment_id in [i64::MAX, line] {
            tx.send(StorageCmd::Meeting(meetings::MeetingCmd::AssignSpeaker {
                id: "test-meeting".into(),
                segment_id,
                key: Some("them:0".into()),
                reply: reply.clone(),
            }))
            .unwrap();
        }
        drop(tx);
        let ctx = egui::Context::default();
        let (wake, wakes) = mpsc::channel();
        ctx.set_repaint_observer(move |info| wake.send(info.viewport_id).unwrap());
        let generations = Arc::new(Generations::default());
        worker_loop(store, rx, generations.clone(), dir.path(), ctx).unwrap();
        assert_eq!(
            wakes.try_iter().collect::<Vec<_>>(),
            [egui::ViewportId::ROOT; 2]
        );
        for _ in 0..2 {
            assert_eq!(
                answers.try_recv().unwrap(),
                Err(meetings::ASSIGN_FAILED.to_owned())
            );
        }
        assert_eq!(generations.all.load(Ordering::Acquire), 0);
        assert_eq!(generations.dictation.load(Ordering::Acquire), 0);
    }

    #[test]
    fn shutdown_commits_what_the_pump_queued_before_hanging_up() {
        // The ordinary quit: the pump sends the last dictation and exits, and
        // that record must land before the process does.
        let handle = handle_in_memory();
        let generations = Arc::clone(&handle.generations);
        let pump = handle.sender();
        pump.send(record_cmd(true, KEEP_ALL)).expect("queued");
        drop(pump);
        drop(handle);
        assert_eq!(generations.all.load(Ordering::Acquire), 1);
        assert_eq!(generations.dictation.load(Ordering::Acquire), 1);
    }

    #[test]
    fn shutdown_does_not_wait_on_a_pump_an_abandoned_dictation_keeps_open() {
        // A pipeline worker left inside a stalled request keeps the pump, and
        // so this sender, alive. Quitting used to wait for it.
        let handle = handle_in_memory();
        let pump = handle.sender();
        let started = std::time::Instant::now();
        drop(handle);
        assert!(started.elapsed() < SHUTDOWN_GRACE * 4);
        drop(pump);
    }

    #[test]
    fn record_command_persists_and_reports_a_change() {
        let mut store = Store::open_in_memory().expect("open");
        let changed = apply(&mut store, no_meetings(), record_cmd(true, KEEP_ALL)).expect("apply");
        assert!(changed);

        let entries = store.entries(None, 10, 0).expect("entries");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].final_text, "three final words");
        assert!(entries[0].delivered);
        assert!(entries[0].ts_ms > 0, "persist time stamps the entry");
        assert_eq!(store.stats().expect("stats").total_ms, 800);
    }

    #[test]
    fn an_undelivered_record_is_a_flagged_history_row_and_no_statistic() {
        let mut store = Store::open_in_memory().expect("open");
        let changed = apply(
            &mut store,
            no_meetings(),
            StorageCmd::RecordUndelivered {
                record: record(),
                retention: KEEP_ALL,
            },
        )
        .expect("apply");
        assert!(changed, "History must repaint to show the row");

        let entries = store.entries(None, 10, 0).expect("entries");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].final_text, "three final words");
        assert!(!entries[0].delivered);
        assert_eq!(store.stats().expect("stats").dictations, 0);
    }

    #[test]
    fn capture_off_records_no_content_but_still_reports_a_change() {
        let mut store = Store::open_in_memory().expect("open");
        let changed = apply(&mut store, no_meetings(), record_cmd(false, KEEP_ALL)).expect("apply");
        assert!(changed, "the stats tick must still repaint the UI");
        assert_eq!(store.entry_count(None).expect("count"), 0);
        assert_eq!(store.stats().expect("stats").dictations, 1);
    }

    #[test]
    fn record_prunes_with_the_policy_it_carries() {
        let mut store = Store::open_in_memory().expect("open");
        let tight = Retention {
            max_entries: 2,
            max_age_days: 90,
        };
        for _ in 0..4 {
            apply(&mut store, no_meetings(), record_cmd(true, tight)).expect("apply");
        }
        assert_eq!(store.entry_count(None).expect("count"), 2);
        assert_eq!(store.stats().expect("stats").dictations, 4);
    }

    #[test]
    fn prune_reports_change_only_when_rows_went() {
        let mut store = Store::open_in_memory().expect("open");
        assert!(
            !apply(&mut store, no_meetings(), StorageCmd::Prune(KEEP_ALL)).expect("apply"),
            "an empty prune must not repaint"
        );
        for _ in 0..3 {
            apply(&mut store, no_meetings(), record_cmd(true, KEEP_ALL)).expect("apply");
        }
        let tight = Retention {
            max_entries: 1,
            max_age_days: 90,
        };
        assert!(apply(&mut store, no_meetings(), StorageCmd::Prune(tight)).expect("apply"));
        assert_eq!(store.entry_count(None).expect("count"), 1);
    }

    #[test]
    fn delete_and_clear_touch_entries_only_and_reset_touches_stats_only() {
        let mut store = Store::open_in_memory().expect("open");
        for _ in 0..2 {
            apply(&mut store, no_meetings(), record_cmd(true, KEEP_ALL)).expect("apply");
        }
        let key = EntryKey::from(&store.entries(None, 1, 0).expect("entries")[0]);
        let stale = EntryKey {
            ts_ms: key.ts_ms - 1,
            ..key
        };
        assert!(!apply(&mut store, no_meetings(), StorageCmd::DeleteEntry(stale)).unwrap());
        assert_eq!(store.entry_count(None).unwrap(), 2);
        assert!(apply(&mut store, no_meetings(), StorageCmd::DeleteEntry(key)).expect("delete"));
        assert!(
            !apply(&mut store, no_meetings(), StorageCmd::DeleteEntry(key)).expect("re-delete"),
            "a missing id is not a change"
        );
        assert!(apply(&mut store, no_meetings(), StorageCmd::ClearEntries).expect("clear"));
        assert_eq!(store.stats().expect("stats").dictations, 2);

        assert!(apply(&mut store, no_meetings(), StorageCmd::ResetStats).expect("reset"));
        assert_eq!(store.stats().expect("stats").dictations, 0);
    }

    #[test]
    fn policy_mirrors_the_history_settings() {
        let mut settings = Settings::default();
        settings.history.capture = false;
        settings.history.max_entries = 42;
        settings.history.max_age_days = 7;
        let policy = record_policy(&settings);
        assert!(!policy.capture);
        assert_eq!(policy.retention.max_entries, 42);
        assert_eq!(policy.retention.max_age_days, 7);
    }
}
