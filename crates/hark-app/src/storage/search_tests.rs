use super::search::{Progress, Search, Ticket};
use super::*;
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

/// Storage over a real encrypted file whose search thread waits, inside its
/// first search, until [`Gate::open`]: "still searching" without a clock.
pub(crate) struct Gated {
    pub handle: StorageHandle,
    pub gate: Gate,
    /// A second writer, for writes the handle's generation has not seen.
    pub store: Store,
    _dir: tempfile::TempDir,
}

pub(crate) struct Gate(Sender<()>);

impl Gate {
    pub fn open(&self) {
        self.0.send(()).expect("search thread");
    }
}

impl Gated {
    /// `seed` runs before the threads start.
    pub fn new(seed: impl FnOnce(&mut Store)) -> Gated {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hark.db");
        let master = hark_crypto::MasterKey::generate().expect("key");
        let keys = hark_crypto::StorageKeys::from_master(&master, &[]).expect("keys");
        let open = move || Store::open_encrypted(&path, keys.store());
        let mut store = open().expect("store");
        seed(&mut store);
        let (tx, rx) = mpsc::channel();
        let (writer, reader) = (open().expect("writer"), open().expect("reader"));
        let handle = start(
            writer,
            reader,
            Box::new(move || {
                let _ = rx.recv();
                open()
            }),
            None,
            dir.path().join("meetings"),
            egui::Context::default(),
        );
        Gated {
            handle,
            gate: Gate(tx),
            store,
            _dir: dir,
        }
    }

    /// Run a write and wait until the pages can see it.
    pub fn write(&self, cmd: StorageCmd) {
        let before = self.handle.generation();
        self.handle.send(cmd);
        wait_for(|| (self.handle.generation() != before).then_some(()));
    }
}

pub(crate) fn wait_for<T>(mut ready: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub(crate) fn dictation(ts_ms: i64, text: &str) -> NewDictation {
    NewDictation {
        ts_ms,
        raw_text: text.to_string(),
        final_text: text.to_string(),
        voice: "clean".to_string(),
        stt_provider: "deepgram".to_string(),
        stt_model: "nova-3".to_string(),
        cleanup_model: None,
        invocation: None,
        audio_ms: 1_000,
        stt_ms: 200,
        cleanup_ms: None,
        total_ms: 300,
        spellbook_replacements: None,
        foreground_app: None,
        delivered: true,
    }
}

fn settle<T>(ticket: &Ticket<T>) -> Progress<T> {
    wait_for(|| match ticket.poll() {
        Progress::Searching => None,
        settled => Some(settled),
    })
}

#[test]
fn the_newest_request_wins_and_the_connection_opens_once_at_the_first() {
    let opens = Arc::new(AtomicUsize::new(0));
    let (gate, gated) = mpsc::channel::<()>();
    let counted = Arc::clone(&opens);
    let search = Search::start(
        Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = gated.recv();
            Store::open_in_memory()
        }),
        egui::Context::default(),
    );
    assert_eq!(opens.load(Ordering::SeqCst), 0, "opened before any search");
    let first = search.entries("b", 100);
    wait_for(|| (opens.load(Ordering::SeqCst) == 1).then_some(()));
    let second = search.meetings("bu");
    let third = search.entries("bud", 100);
    // An abandoned older ticket must not take the newest request with it.
    drop(second);
    gate.send(()).expect("search thread");
    assert!(matches!(settle(&third), Progress::Done(Ok(_))));
    // The first was mid-open when it was replaced, so it either stopped at a
    // row or had none to stop at; the page has moved on either way.
    drop(first);
    assert!(matches!(
        settle(&search.entries("x", 1)),
        Progress::Done(Ok(_))
    ));
    assert_eq!(opens.load(Ordering::SeqCst), 1);
}

#[test]
fn a_failed_open_is_reported_and_the_next_search_tries_again() {
    let opens = AtomicUsize::new(0);
    let search = Search::start(
        Box::new(move || match opens.fetch_add(1, Ordering::SeqCst) {
            0 => Err(StoreError::EncryptedWithoutKey),
            _ => Store::open_in_memory(),
        }),
        egui::Context::default(),
    );
    match settle(&search.entries("x", 1)) {
        Progress::Done(Err(e)) => assert!(e.contains("storage key"), "{e}"),
        _ => panic!("the failure was not reported"),
    }
    assert!(matches!(
        settle(&search.entries("x", 1)),
        Progress::Done(Ok(_))
    ));
}

#[test]
fn a_dead_search_thread_is_an_error_and_wakes_the_page() {
    let ctx = egui::Context::default();
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    ctx.set_request_repaint_callback(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let search = Search::start(Box::new(|| panic!("test: search thread dies")), ctx);
    assert!(matches!(
        settle(&search.entries("x", 1)),
        Progress::Done(Err(_))
    ));
    wait_for(|| (wakes.load(Ordering::SeqCst) > 0).then_some(()));
    // Asked after the thread is gone: still an answer, not a hang.
    assert!(matches!(
        settle(&search.meetings("x")),
        Progress::Done(Err(_))
    ));
}

#[test]
fn quitting_does_not_wait_for_a_search() {
    let gated = Gated::new(|_| {});
    let ticket = gated.handle.search().entries("x", 1);
    let started = Instant::now();
    // The gate stays shut: the search thread is stuck opening its connection.
    drop(gated.handle);
    assert!(started.elapsed() < SHUTDOWN_GRACE * 10);
    drop(ticket);
}
