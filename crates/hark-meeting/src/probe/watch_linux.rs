//! Change notification for the PipeWire probe. The worker only wakes the
//! coordinator; snapshots and detector decisions remain with their owner.
//!
//! One dedicated thread holds a PipeWire connection and listens for node
//! globals appearing or disappearing: an app opening the mic creates a
//! `Stream/Input/Audio` node and closing it removes one.
//! A slow backstop poll remains the coordinator's regardless (browser window
//! titles change under no PipeWire event).

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

/// The loop timer's period: bounds shutdown, and nothing else needs waking.
const TICK: Duration = Duration::from_millis(200);

/// A PipeWire graph watch, with explicit shutdown independent of the
/// callback's channel. Drop this before waiting for that channel to
/// disconnect.
pub struct ChangeWatcher {
    stop: Arc<AtomicBool>,
    done: mpsc::Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl ChangeWatcher {
    /// Start observing graph changes. `on_change` must only enqueue a wakeup
    /// and return; graph contents never leave this worker. An unreachable
    /// session manager is an error so the caller keeps its polling backstop.
    pub fn start(on_change: impl FnMut() + Send + 'static) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::sync_channel::<io::Result<()>>(1);
        let (done_tx, done) = mpsc::channel::<()>();

        let worker_stop = stop.clone();
        let thread = std::thread::Builder::new()
            .name("hark-meeting-graph".into())
            .spawn(move || {
                let _done = done_tx;
                // The whole pipewire-rs stack is created here, inside the
                // thread that owns it: its Rc types are not Send, by design.
                let (mainloop, core, registry) = match super::connect() {
                    Ok(made) => made,
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                if worker_stop.load(Ordering::SeqCst) {
                    return;
                }
                // Both registry callbacks share one FnMut: they run on this
                // thread only, so an Rc<RefCell> is exact.
                let notify_add = Rc::new(RefCell::new(on_change));
                let notify_remove = notify_add.clone();

                let _node_l = registry
                    .add_listener_local()
                    .global(move |obj| {
                        if obj.type_ == pipewire::types::ObjectType::Node {
                            (notify_add.borrow_mut())();
                        }
                    })
                    .global_remove(move |_id| (notify_remove.borrow_mut())())
                    .register();

                // A dead connection must retire the watcher: without this it
                // would report alive while never firing again.
                let error_quit = mainloop.clone();
                let _core_l = core
                    .add_listener_local()
                    .error(move |id, _seq, res, _message| {
                        if id == pipewire::core::PW_ID_CORE {
                            log::warn!("meeting graph watcher lost the connection ({res})");
                            error_quit.quit();
                        }
                    })
                    .register();
                let quit = mainloop.clone();
                let timer_stop = worker_stop.clone();
                let timer = mainloop.loop_().add_timer(move |_| {
                    if timer_stop.load(Ordering::SeqCst) {
                        quit.quit();
                    }
                });
                if timer
                    .update_timer(Some(TICK), Some(TICK))
                    .into_result()
                    .is_err()
                {
                    let _ =
                        ready_tx.send(Err(io::Error::other("cannot arm the graph watcher timer")));
                    return;
                }
                if ready_tx.send(Ok(())).is_err() || worker_stop.load(Ordering::SeqCst) {
                    return;
                }
                mainloop.run();
            })
            .map_err(|e| io::Error::other(format!("cannot spawn the watcher thread: {e}")))?;
        wait_for_ready(&ready_rx, &stop, Duration::from_secs(2))?;
        Ok(Self {
            stop,
            done,
            thread: Some(thread),
        })
    }

    /// False after the connection failed or the worker exited. The caller
    /// should keep polling and may recreate the watch on a later backstop.
    pub fn is_alive(&self) -> bool {
        // The done channel disconnects exactly when the worker returns.
        self.done.try_recv() == Err(mpsc::TryRecvError::Empty)
    }
}

fn wait_for_ready(
    ready: &mpsc::Receiver<io::Result<()>>,
    stop: &AtomicBool,
    timeout: Duration,
) -> io::Result<()> {
    ready.recv_timeout(timeout).map_err(|error| {
        // The worker can still buffer success before this receiver drops.
        // Its timer must see cancellation even when that send succeeds.
        stop.store(true, Ordering::SeqCst);
        io::Error::other(error)
    })?
}

impl Drop for ChangeWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if self.done.recv_timeout(TICK * 4) == Err(mpsc::RecvTimeoutError::Timeout) {
            // The worker owns its connection and callback until it exits, so
            // a wedged callback cannot make app shutdown hang.
            log::warn!("meeting graph watcher still busy at shutdown; not waiting");
            return;
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_cancels_even_if_late_readiness_is_buffered() {
        let (tx, rx) = mpsc::sync_channel(1);
        let stop = AtomicBool::new(false);
        assert!(wait_for_ready(&rx, &stop, Duration::ZERO).is_err());
        // Simulate the worker winning the race with receiver destruction.
        tx.send(Ok(())).unwrap();
        assert!(stop.load(Ordering::SeqCst));
    }
}
