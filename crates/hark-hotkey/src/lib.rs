//! Hark push-to-talk source. A low-level key hook on a dedicated
//! message-loop thread emits clean chord edges (default: hold Left Ctrl +
//! Left Win to record, release either to stop).
//!
//! The `spawn_listener` boundary is the platform seam: `hook_win.rs`
//! (WH_KEYBOARD_LL), `hook_linux.rs` (evdev), and `hook_mac.rs`
//! (CGEventTap) implement the same chord-edge contract.

pub mod capture;
pub mod edges;
pub mod keycode;
pub mod known;
mod shortcuts;

#[cfg(windows)]
mod hook_win;

#[cfg(target_os = "macos")]
mod hook_mac;
#[cfg(any(target_os = "macos", test))]
mod known_mac;
#[cfg(target_os = "macos")]
mod mac_ffi;
#[cfg(any(target_os = "macos", test))]
mod mac_keycode;

#[cfg(target_os = "linux")]
mod evdev_nodes;
#[cfg(target_os = "linux")]
mod hook_linux;

pub use capture::{CaptureBuffer, CaptureEvent, HeldScan, Rejected};
pub use edges::{pretty_chord, ChordParseError, ChordTracker, PttChord, PttEvent};
pub use keycode::{KeyClass, PttKeyCode, ALL_KEYS};
pub use known::{KnownShortcut, Tier};
pub use shortcuts::ShortcutEvent;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum HotkeyError {
    #[error(transparent)]
    Chord(#[from] ChordParseError),
    #[error("cannot install the keyboard hook: {0}")]
    Install(String),
    #[error("shortcuts conflict with each other; adjust the overlapping keybind")]
    ConflictingChords,
    #[error("push-to-talk is not implemented for this platform yet")]
    UnsupportedPlatform,
}

/// A tap on the listener's raw key stream, for the settings recorder.
///
/// The recorder used to install a *second* `WH_KEYBOARD_LL` hook of its own.
/// On real hardware that hook installs, reports itself alive, pumps messages,
/// and is never called — while the push-to-talk hook, same code, same thread
/// shape, delivers every key. Rather than keep guessing at why, capture now
/// rides the hook that demonstrably works: one relaxed atomic load per key
/// event decides whether the callback feeds the chord tracker or forwards the
/// raw edge here.
pub struct CaptureTap {
    /// Set while the settings UI is recording. Relaxed on both ends: the
    /// worst a stale read can do is forward one edge either side of the flip.
    on: AtomicBool,
    /// Retiring the owner is distinct from a native listener dying unexpectedly.
    retired: AtomicBool,
    /// A rapid disarm/re-arm can happen within one Windows scan interval.
    /// Each scan must belong to exactly one recording.
    scan_id: AtomicU64,
    /// Edges the hook callback forwarded, and edges the physical-state scanner
    /// supplied, counted apart. Together they answer the question a single
    /// total cannot: whether the hook is telling us everything the keyboard is
    /// actually doing. A recording that only completes because the scanner
    /// filled gaps is a hook that is dropping events, visible on sight.
    hook_edges: AtomicU64,
    polled_edges: AtomicU64,
    /// The listener thread's liveness, shared so a recorder can tell a hook
    /// that died from one that is merely quiet.
    alive: Arc<AtomicBool>,
    tx: Sender<CaptureEvent>,
}

/// How many key edges each source has contributed to the recording in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureCounts {
    pub hook: u64,
    pub polled: u64,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl CaptureTap {
    pub(crate) fn new(tx: Sender<CaptureEvent>, alive: Arc<AtomicBool>) -> CaptureTap {
        CaptureTap {
            on: AtomicBool::new(false),
            retired: AtomicBool::new(false),
            scan_id: AtomicU64::new(0),
            hook_edges: AtomicU64::new(0),
            polled_edges: AtomicU64::new(0),
            alive,
            tx,
        }
    }

    /// Called from the hook callback. Must stay lean: a relaxed load, a relaxed
    /// add and a channel send — no allocation, no I/O, no locks (Windows
    /// silently removes low-level hooks whose callback overruns
    /// `LowLevelHooksTimeout`).
    ///
    /// Returns true when the edge was consumed, so the caller skips the tracker
    /// and a chord pressed while recording cannot start a dictation. A send
    /// that fails disarms the tap and returns false: the receiver is gone, and
    /// a tap left armed against a dead channel would swallow every chord-capable
    /// key for the rest of the session — push-to-talk silently dead forever.
    pub(crate) fn forward(&self, key: PttKeyCode, down: bool) -> bool {
        if !self.on.load(Ordering::Relaxed) {
            return false;
        }
        self.hook_edges.fetch_add(1, Ordering::Relaxed);
        if self.tx.send(CaptureEvent { key, down }).is_err() {
            self.on.store(false, Ordering::Relaxed);
            return false;
        }
        true
    }

    fn standalone(tx: Sender<CaptureEvent>) -> Arc<Self> {
        let tap = Arc::new(Self::new(tx, Arc::new(AtomicBool::new(true))));
        tap.on.store(true, Ordering::Relaxed);
        tap
    }

    fn start_scanner(self: &Arc<Self>) {
        // evdev and Quartz continue delivering events with Hark focused.
        #[cfg(windows)]
        hook_win::spawn_scanner(self.clone(), self.scan_id.load(Ordering::Acquire));
    }

    fn disarm(&self) {
        self.on.store(false, Ordering::Release);
        self.scan_id.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn scanning(&self, id: u64) -> bool {
        self.armed() && self.is_alive() && self.scan_id.load(Ordering::Acquire) == id
    }

    /// Called from the scanner thread, never from the hook callback.
    pub(crate) fn emit_polled(&self, id: u64, event: CaptureEvent) {
        if !self.scanning(id) {
            return;
        }
        self.polled_edges.fetch_add(1, Ordering::Relaxed);
        if self.tx.send(event).is_err() {
            self.disarm();
        }
    }

    pub(crate) fn armed(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    pub fn counts(&self) -> CaptureCounts {
        CaptureCounts {
            hook: self.hook_edges.load(Ordering::Relaxed),
            polled: self.polled_edges.load(Ordering::Relaxed),
        }
    }

    /// Total edges seen, for the "N key events seen" readout.
    pub fn edges_seen(&self) -> u64 {
        let c = self.counts();
        c.hook + c.polled
    }

    /// Is the hook that feeds this tap still installed?
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    /// True after a deliberate listener teardown, e.g. a settings restart.
    pub fn retired(&self) -> bool {
        self.retired.load(Ordering::Acquire)
    }
}

/// Clear the handle's liveness flag on every listener thread exit, including
/// unwinding, so `ListenerHandle::is_alive` never reports a dead hook as live.
struct AliveGuard(Arc<AtomicBool>);

impl Drop for AliveGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// A running push-to-talk listener. Dropping it stops the hook thread.
pub struct ListenerHandle {
    #[cfg_attr(not(windows), allow(dead_code))]
    thread_id: u32,
    /// Cleared by the hook thread as its last act. Two things depend on it:
    /// callers can tell a hook that died on its own from one that is still
    /// listening, and teardown skips posting to a thread id the OS may already
    /// have recycled onto somebody else's thread.
    alive: Arc<AtomicBool>,
    /// Wakes the evdev listener out of `poll` so teardown is immediate rather
    /// than waiting out a rescan timeout. Windows has no equivalent field: its
    /// hook thread is stopped by posting WM_QUIT to `thread_id`.
    #[cfg(target_os = "linux")]
    stop: hook_linux::Stopper,
    #[cfg(target_os = "macos")]
    stop: Arc<AtomicBool>,
    /// Shared by the native hook and, on Windows, its recorder backstop.
    tap: Option<Arc<CaptureTap>>,
    /// The shared listener retains this receiver. A standalone recorder
    /// owns its receiver directly and cannot be armed a second time.
    capture_rx: Option<Receiver<CaptureEvent>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ListenerHandle {
    /// Is the hook still installed? False once the hook thread has exited on
    /// its own — the receiver went away, or the install was torn down by the
    /// OS. A recording UI that ignores this shows "press your keys..." forever
    /// against a hook that is no longer listening.
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    /// Start forwarding raw key edges to the settings recorder instead of the
    /// chord tracker, and start the physical-state scanner that backs it up.
    ///
    /// The receiver deliberately never leaves this handle. It used to be taken
    /// on arm and handed back on disarm, which meant a pipeline restart
    /// mid-recording stored the old, disconnected receiver into the *new*
    /// listener — after which the edge counter climbed forever and nothing ever
    /// recorded, with `try_recv` unable to tell Empty from Disconnected.
    pub fn arm_capture(&self) -> Option<Arc<CaptureTap>> {
        let tap = self.tap.clone()?;
        let rx = self.capture_rx.as_ref()?;
        tap.disarm();
        // Stale edges from a previous arm would be attributed to this one, and a
        // leftover release would complete a "chord" the user never pressed.
        while rx.try_recv().is_ok() {}
        tap.hook_edges.store(0, Ordering::Relaxed);
        tap.polled_edges.store(0, Ordering::Relaxed);
        tap.on.store(true, Ordering::Relaxed);
        tap.start_scanner();
        Some(tap)
    }

    /// Edge counts for an owned recorder, including its Windows scanner.
    pub fn capture_counts(&self) -> CaptureCounts {
        self.tap
            .as_ref()
            .map_or(CaptureCounts { hook: 0, polled: 0 }, |tap| tap.counts())
    }

    /// Stop forwarding; the chord tracker takes the stream back and the scanner
    /// thread retires on its next tick.
    pub fn disarm_capture(&self) {
        if let Some(tap) = &self.tap {
            tap.disarm();
        }
    }

    /// Drain whatever either source has produced since the last call.
    pub fn drain_capture(&self, mut f: impl FnMut(CaptureEvent)) {
        let Some(rx) = self.capture_rx.as_ref() else {
            return;
        };
        while let Ok(edge) = rx.try_recv() {
            f(edge);
        }
    }
}

impl Drop for ListenerHandle {
    fn drop(&mut self) {
        if let Some(tap) = &self.tap {
            tap.retired.store(true, Ordering::Release);
            tap.disarm();
        }
        #[cfg(windows)]
        if self.alive.load(Ordering::Acquire) {
            hook_win::stop_listener(self.thread_id);
        }
        #[cfg(target_os = "linux")]
        self.stop.stop();
        #[cfg(target_os = "macos")]
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Can this platform record a shortcut by watching real key edges? False
/// wherever [`spawn_capture`] would fail, so the settings UI can offer the
/// typed fallback instead of a button that only ever reports an error.
pub fn capture_supported() -> bool {
    cfg!(any(windows, target_os = "linux", target_os = "macos"))
}

/// Start listening for the chord; edges arrive on `tx`. One listener per
/// process. Blocks until the hook is installed (or failed).
/// `swallow_locks`: suppress the Caps/Scroll Lock toggle when the lock key is
/// pressed as part of this chord. Off makes the hook observe-only, exactly as
/// it was; the setting exists because none of the suppression is verifiable
/// without real Windows hardware, and a config line beats waiting for a build.
/// **Windows only.** Suppressing one key on Linux would need `EVIOCGRAB`,
/// which takes the whole device and would stop every other keystroke reaching
/// the focused app; the Linux listener logs the setting as inert and observes.
pub fn spawn_listener(
    chord: PttChord,
    swallow_locks: bool,
    tx: Sender<PttEvent>,
) -> Result<ListenerHandle, HotkeyError> {
    #[cfg(windows)]
    {
        hook_win::spawn_listener(chord, swallow_locks, tx)
    }
    #[cfg(target_os = "linux")]
    {
        hook_linux::spawn_listener(chord, swallow_locks, tx)
    }
    #[cfg(target_os = "macos")]
    {
        hook_mac::spawn_listener(chord, swallow_locks, tx)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (chord, swallow_locks, tx);
        Err(HotkeyError::UnsupportedPlatform)
    }
}

/// One native listener for dictation, the optional meeting toggle, and the
/// optional paste-last shortcut. The caller owns routing, so an unavailable
/// dictation provider cannot disable meeting shortcuts.
pub fn spawn_shared_listener(
    chord: PttChord,
    swallow_locks: bool,
    meeting: Option<PttChord>,
    paste_last: Option<PttChord>,
    tx: Sender<ShortcutEvent>,
) -> Result<ListenerHandle, HotkeyError> {
    if meeting.as_ref().is_some_and(|m| chord.conflicts_with(m)) {
        return Err(HotkeyError::ConflictingChords);
    }
    if paste_last
        .as_ref()
        .is_some_and(|p| p.conflicts_as_paste_last(&chord))
    {
        return Err(HotkeyError::ConflictingChords);
    }
    if let (Some(m), Some(p)) = (&meeting, &paste_last) {
        if m.conflicts_with(p) {
            return Err(HotkeyError::ConflictingChords);
        }
    }
    #[cfg(windows)]
    {
        hook_win::spawn_shared_listener(chord, swallow_locks, meeting, paste_last, tx)
    }
    #[cfg(target_os = "macos")]
    {
        hook_mac::spawn_shared_listener(chord, swallow_locks, meeting, paste_last, tx)
    }
    #[cfg(target_os = "linux")]
    {
        hook_linux::spawn_shared_listener(chord, swallow_locks, meeting, paste_last, tx)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (chord, swallow_locks, meeting, paste_last, tx);
        Err(HotkeyError::UnsupportedPlatform)
    }
}

/// Start recording a shortcut: every chord-capable key press/release arrives
/// on `tx` (injected events filtered) so the settings UI can build a chord
/// with `CaptureBuffer`. Same install/teardown contract as `spawn_listener`;
/// dropping the handle stops the hook. Only one hook should run at a time, so
/// the caller pauses the push-to-talk listener while recording.
pub fn spawn_capture(tx: Sender<CaptureEvent>) -> Result<ListenerHandle, HotkeyError> {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        let tap = CaptureTap::standalone(tx);
        #[cfg(windows)]
        let mut handle = hook_win::spawn_capture(tap.clone())?;
        #[cfg(target_os = "linux")]
        let mut handle = hook_linux::spawn_capture(tap.clone())?;
        #[cfg(target_os = "macos")]
        let mut handle = hook_mac::spawn_capture(tap.clone())?;
        tap.start_scanner();
        handle.tap = Some(tap);
        Ok(handle)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = tx;
        Err(HotkeyError::UnsupportedPlatform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn standalone_scanner_can_complete_a_shortcut_with_a_silent_hook() {
        let (tx, rx) = mpsc::channel();
        let tap = CaptureTap::standalone(tx);
        let mut scan = HeldScan::new(|_| false);
        for held in [true, false] {
            scan.tick(
                |key| held && matches!(key, PttKeyCode::LCtrl | PttKeyCode::F12),
                |edge| tap.emit_polled(0, edge),
            );
        }
        let mut buffer = CaptureBuffer::new();
        let chords = rx
            .try_iter()
            .filter_map(|e| buffer.on_event(e.key, e.down))
            .collect::<Vec<_>>();
        assert_eq!(chords, [PttChord::parse("LCtrl+F12").unwrap()]);
        assert_eq!(tap.counts(), CaptureCounts { hook: 0, polled: 4 });
    }

    #[test]
    fn disconnected_or_replaced_scanners_cannot_continue_recording() {
        let (tx, rx) = mpsc::channel();
        let tap = CaptureTap::standalone(tx);
        let edge = CaptureEvent {
            key: PttKeyCode::F12,
            down: true,
        };
        assert!(tap.scanning(0));
        tap.disarm();
        tap.on.store(true, Ordering::Relaxed);
        assert!(!tap.scanning(0));
        tap.emit_polled(0, edge);
        assert!(rx.try_recv().is_err());
        assert!(tap.scanning(1));
        drop(rx);
        tap.emit_polled(1, edge);
        assert!(!tap.armed());
    }

    #[test]
    fn an_unexpected_listener_exit_stops_scanning_without_signalling_a_restart() {
        let (tx, _rx) = mpsc::channel();
        let tap = CaptureTap::standalone(tx);
        drop(AliveGuard(tap.alive.clone()));
        assert!(!tap.scanning(0));
        assert!(!tap.retired());
    }
}
