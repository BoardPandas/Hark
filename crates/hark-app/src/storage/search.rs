//! The search thread. Encryption at rest means a search decrypts every row, so
//! it takes seconds on a large database: too long for the UI thread, and too
//! long for the storage worker, which has dictations to save.
//!
//! Only the newest request matters. Asking again, or dropping the [`Ticket`],
//! stops a scan at its next row. Nothing decrypted outlives a search: this
//! thread holds a connection, never transcripts or an index of them.

use hark_store::{EntrySearch, MeetingSummary, Store, StoreError};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Shown when the thread is gone, which only a bug (a panic) can cause.
const WORKER_GONE: &str = "Search stopped working. Restart Hark to search again.";

/// No request has this number, so storing it as the newest cancels them all.
const NONE: u64 = 0;

/// Opens the thread's own connection.
pub(super) type Open = Box<dyn Fn() -> Result<Store, StoreError> + Send>;

enum Job {
    Entries {
        query: String,
        limit: u32,
        reply: Sender<Result<EntrySearch, StoreError>>,
    },
    Meetings {
        query: String,
        reply: Sender<Result<Vec<MeetingSummary>, StoreError>>,
    },
}

/// The UI side of the search thread.
pub struct Search {
    tx: Option<Sender<(u64, Job)>>,
    /// Number of the request still wanted; a scan for any other one stops.
    newest: Arc<AtomicU64>,
    issued: AtomicU64,
    worker: Option<JoinHandle<()>>,
    /// Disconnects when the thread returns; never carries a value.
    worker_done: Receiver<()>,
}

/// A search on its way. Dropping it cancels the search.
pub struct Ticket<T> {
    number: u64,
    newest: Arc<AtomicU64>,
    rx: Receiver<Result<T, StoreError>>,
}

/// What a [`Ticket`] has to say so far.
pub enum Progress<T> {
    Searching,
    Done(Result<T, String>),
    /// Another page's search took this one's place: ask again.
    Superseded,
}

impl<T> Ticket<T> {
    pub fn poll(&self) -> Progress<T> {
        match self.rx.try_recv() {
            Ok(Err(StoreError::Cancelled)) => Progress::Superseded,
            Ok(result) => Progress::Done(result.map_err(|e| {
                // Causes only: a store error never carries transcript content.
                log::error!("search failed: {e}");
                e.to_string()
            })),
            Err(TryRecvError::Empty) => Progress::Searching,
            Err(TryRecvError::Disconnected) => Progress::Done(Err(WORKER_GONE.to_string())),
        }
    }
}

#[cfg(test)]
impl<T> Ticket<T> {
    /// A ticket answered by hand.
    pub fn by_hand() -> (Ticket<T>, Sender<Result<T, StoreError>>) {
        let (tx, rx) = mpsc::channel();
        let newest = Arc::new(AtomicU64::new(1));
        (
            Ticket {
                number: 1,
                newest,
                rx,
            },
            tx,
        )
    }
}

impl<T> Drop for Ticket<T> {
    fn drop(&mut self) {
        // Only while it is still the newest: a later request must survive.
        let _ =
            self.newest
                .compare_exchange(self.number, NONE, Ordering::AcqRel, Ordering::Relaxed);
    }
}

impl Search {
    /// Start the thread. `open` runs on it, at the first search: opening scans
    /// every table and can wait behind a write.
    pub(super) fn start(open: Open, ctx: egui::Context) -> Search {
        let (tx, rx) = mpsc::channel();
        let newest = Arc::new(AtomicU64::new(NONE));
        let worker_newest = Arc::clone(&newest);
        let (done_tx, worker_done) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("hark-search".to_string())
            .spawn(move || {
                let _done: Sender<()> = done_tx;
                // Declared before the loop runs so that a panic drops every
                // reply first and then wakes the page waiting on one.
                let _wake = WakeOnExit(ctx.clone());
                worker_loop(rx, &open, &worker_newest, &ctx);
            })
            .expect("spawning the search thread cannot fail");
        Search {
            tx: Some(tx),
            newest,
            issued: AtomicU64::new(NONE),
            worker: Some(worker),
            worker_done,
        }
    }

    /// The newest `limit` dictations matching `query`.
    pub fn entries(&self, query: &str, limit: u32) -> Ticket<EntrySearch> {
        let query = query.to_string();
        self.ask(|reply| Job::Entries {
            query,
            limit,
            reply,
        })
    }

    /// Every meeting matching `query`.
    pub fn meetings(&self, query: &str) -> Ticket<Vec<MeetingSummary>> {
        let query = query.to_string();
        self.ask(|reply| Job::Meetings { query, reply })
    }

    fn ask<T>(&self, job: impl FnOnce(Sender<Result<T, StoreError>>) -> Job) -> Ticket<T> {
        let number = self.issued.fetch_add(1, Ordering::Relaxed) + 1;
        self.newest.store(number, Ordering::Release);
        let (reply, rx) = mpsc::channel();
        if let Some(tx) = &self.tx {
            // A failed send drops the reply sender, which `poll` reports.
            let _ = tx.send((number, job(reply)));
        }
        Ticket {
            number,
            newest: Arc::clone(&self.newest),
            rx,
        }
    }
}

impl Drop for Search {
    /// Stop the scan in progress and join. Bounded like the storage worker's
    /// shutdown, for a connection still opening behind someone else's write.
    fn drop(&mut self) {
        self.newest.store(NONE, Ordering::Release);
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            match self.worker_done.recv_timeout(super::SHUTDOWN_GRACE) {
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    log::warn!("search: still opening the database; not waiting for it")
                }
                _ => {
                    let _ = worker.join();
                }
            }
        }
    }
}

struct WakeOnExit(egui::Context);

impl Drop for WakeOnExit {
    fn drop(&mut self) {
        crate::app::wake_ui(&self.0);
    }
}

fn worker_loop(rx: Receiver<(u64, Job)>, open: &Open, newest: &AtomicU64, ctx: &egui::Context) {
    let mut store = None;
    while let Ok((number, job)) = rx.recv() {
        let cancelled = || newest.load(Ordering::Acquire) != number;
        match job {
            Job::Entries {
                query,
                limit,
                reply,
            } => {
                let result = run(&mut store, open, &cancelled, |s| {
                    s.search_entries(&query, limit, &cancelled)
                });
                let _ = reply.send(result);
            }
            Job::Meetings { query, reply } => {
                let result = run(&mut store, open, &cancelled, |s| {
                    s.search_meetings(&query, &cancelled)
                });
                let _ = reply.send(result);
            }
        }
        if !cancelled() {
            crate::app::wake_ui(ctx);
        }
    }
}

/// Run one search, opening the connection if there is none yet. A failed open
/// is that search's error, and the next search tries again.
fn run<T>(
    store: &mut Option<Store>,
    open: &Open,
    cancelled: &dyn Fn() -> bool,
    search: impl FnOnce(&Store) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    if cancelled() {
        return Err(StoreError::Cancelled);
    }
    let store = match store {
        Some(store) => store,
        None => store.insert(open()?),
    };
    search(store)
}
