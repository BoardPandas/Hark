//! Cancellation and injection admission shared by one pipeline run.
//! Stopping never takes a lock; only workers serialize clipboard transactions.
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

/// The worker publishes admitted text before borrowing the clipboard. A
/// settings restart can therefore seed its replacement even if the event
/// pump is still forwarding the result (or the paste is still in progress).
#[derive(Clone, Default)]
pub(crate) struct LastText(Arc<Mutex<Option<String>>>);

impl LastText {
    pub fn set(&self, text: Option<String>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = text;
    }

    pub fn get(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

const ACTIVE: u8 = 0;
const INJECTING: u8 = 1;
const CANCELLED: u8 = 2;
static INJECTION: Mutex<()> = Mutex::new(());

const CYCLE: u8 = 1;
const HELD_CLIP: u8 = 2;

#[derive(Default)]
pub(crate) struct RunControl {
    state: AtomicU8,
    /// A new hold may replace retained audio, but a vocabulary refresh may
    /// only retire a run when neither bit is set.
    work: AtomicU8,
}

impl RunControl {
    pub fn cancel(&self) {
        self.state.store(CANCELLED, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.load(Ordering::Acquire) == CANCELLED
    }

    /// Reserve the entire hold/completion cycle at the input boundary.
    pub fn start_cycle(&self) -> bool {
        !self.is_cancelled() && self.work.fetch_or(CYCLE, Ordering::AcqRel) & CYCLE == 0
    }

    pub fn finish_cycle(&self) {
        self.work.fetch_and(!CYCLE, Ordering::Release);
    }

    pub fn has_active_cycle(&self) -> bool {
        self.work.load(Ordering::Acquire) & CYCLE != 0
    }

    pub fn set_clip_held(&self, held: bool) {
        if held {
            self.work.fetch_or(HELD_CLIP, Ordering::Release);
        } else {
            self.work.fetch_and(!HELD_CLIP, Ordering::Release);
        }
    }

    pub fn has_held_clip(&self) -> bool {
        self.work.load(Ordering::Acquire) & HELD_CLIP != 0
    }

    /// Reserve admission in the same operation that checks for a held clip.
    /// The event pump can be several messages behind the worker.
    pub fn try_retire_if_idle(&self) -> bool {
        if self
            .work
            .compare_exchange(0, CYCLE, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        self.cancel();
        true
    }

    /// The CAS is the start of injection: cancellation that wins first
    /// prevents any clipboard mutation. An admitted transaction must finish
    /// restoration, even if stop happens while it is pasting.
    pub fn inject<T>(&self, inject: impl FnOnce() -> T) -> Option<T> {
        let _serial = INJECTION
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        self.state
            .compare_exchange(ACTIVE, INJECTING, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        let _reset = InjectionGuard(self);
        Some(inject())
    }
}

struct InjectionGuard<'a>(&'a RunControl);

impl Drop for InjectionGuard<'_> {
    fn drop(&mut self) {
        // Never revive a run cancelled while its clipboard was borrowed.
        let _ =
            self.0
                .state
                .compare_exchange(INJECTING, ACTIVE, Ordering::AcqRel, Ordering::Acquire);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_cannot_interleave_with_a_hold_or_retire_its_unannounced_clip() {
        let control = RunControl::default();
        assert!(control.start_cycle());
        assert!(!control.try_retire_if_idle());
        control.set_clip_held(true);
        control.finish_cycle();
        assert!(!control.has_active_cycle());
        assert!(!control.try_retire_if_idle());
        assert!(control.start_cycle(), "the held clip can still be retried");
        control.set_clip_held(false);
        assert!(!control.try_retire_if_idle(), "retry still active");
        control.finish_cycle();
        assert!(control.try_retire_if_idle());
        assert!(control.is_cancelled());
        assert!(!control.start_cycle(), "no hold can slip in before stop");
    }

    #[test]
    fn retired_runs_cannot_begin_injection_or_another_cycle() {
        let control = RunControl::default();
        control.cancel();
        assert!(control
            .inject(|| panic!("retired injection executed"))
            .is_none());
        assert!(!control.start_cycle());
    }

    #[test]
    fn stop_during_injection_allows_restoration_without_reviving_the_run() {
        let control = RunControl::default();
        let result = control.inject(|| {
            control.cancel();
            "clipboard restored"
        });
        assert_eq!(result, Some("clipboard restored"));
        assert!(control.is_cancelled());
        assert!(control.inject(|| ()).is_none());
    }

    #[test]
    fn cancellation_prevents_injection_after_another_runs_transaction() {
        let previous = RunControl::default();
        let waiting = std::sync::Arc::new(RunControl::default());
        let worker = previous
            .inject(|| {
                let (ready, received) = std::sync::mpsc::channel();
                let run = waiting.clone();
                let worker = std::thread::spawn(move || {
                    ready.send(()).unwrap();
                    run.inject(|| panic!("cancelled waiter injected"))
                });
                received.recv().unwrap();
                waiting.cancel();
                worker
            })
            .unwrap();
        assert!(worker.join().unwrap().is_none());
    }
}
