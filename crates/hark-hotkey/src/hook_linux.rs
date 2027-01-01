//! evdev push-to-talk hook for Linux. I/O glue: run-on-real-HW (the device
//! scan and live key edges cannot be validated headless).
//!
//! **Why evdev and not X11.** The X11 grab APIs the rest of the ecosystem
//! reaches for are invisible under Wayland, which is now the default session
//! on GNOME and KDE — an X11 hook would leave push-to-talk silently dead for
//! most of the target audience. Reading `/dev/input/event*` sits below the
//! display server, so one implementation covers X11, Wayland and a bare TTY
//! identically. The cost is a permission: the user must be able to read those
//! nodes (the `input` group; see `packaging/70-hark-uinput.rules`).
//!
//! Load-bearing rules, mirroring `hook_win.rs` where the platforms agree:
//! - **One thread owns every device.** `poll(2)` over all keyboard fds plus a
//!   self-pipe; the tracker, the watchdog and the rescan all run on it, so no
//!   lock guards the tracker and no edge can be observed out of order.
//! - **Our own synthesized Ctrl+V must never re-trigger push-to-talk.** There
//!   is no `LLKHF_INJECTED` here: a uinput device is indistinguishable from
//!   real hardware once its events reach `/dev/input`. So the scan skips
//!   devices whose name starts with `Hark` — which is what `hark-inject` names
//!   the virtual keyboard it pastes through. Both ends key off the app name so
//!   the two cannot drift apart; see `hark_inject::VIRTUAL_KEYBOARD_NAME`.
//! - **Observe, never swallow.** Suppressing a key here would need
//!   `EVIOCGRAB`, which takes the device *exclusively* — every other keystroke
//!   would stop reaching the focused app too. So `swallow_locks` is inert on
//!   Linux: a chord containing Caps/Scroll Lock still toggles the lock. The
//!   Windows hook can be surgical about this; the kernel interface cannot.
//! - **Auto-repeat is dropped** (`value == 2`). The tracker deals in edges,
//!   and a held chord would otherwise manufacture a down every ~30 ms and
//!   inflate the recorder's edge counter into nonsense.
//! - **Hotplug is real here.** A USB keyboard plugged in after launch is a new
//!   `eventN` node that no open fd covers, so the loop rescans on a cadence
//!   rather than trusting the set it opened at startup. The rescan lists the
//!   directory and opens only new or changed nodes, never while a chord is
//!   held: this thread also reads the keys, and closing an evdev node stalls
//!   it (`evdev_nodes.rs`).

use crate::edges::{PttChord, PttEvent};
use crate::evdev_nodes::{self, Nodes};
use crate::keycode::{PttKeyCode, ALL_KEYS};
use crate::shortcuts::{ShortcutEvent, ShortcutTracker, Shortcuts};
use crate::{AliveGuard, CaptureTap, HotkeyError, ListenerHandle};
use evdev::{AttributeSetRef, Device, EventType, KeyCode};
use std::io::{ErrorKind, PipeReader, PipeWriter, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use PttKeyCode as K;

/// How often the loop re-checks that a held chord is still physically held.
/// Same reasoning as the Windows watchdog: a release that lands while the
/// device is momentarily unreadable (VT switch, suspend/resume, an unplug
/// mid-hold) would otherwise wedge the tracker engaged forever.
const WATCHDOG_MS: i32 = 250;

/// How often the loop looks for keyboards that appeared or vanished. Also the
/// poll timeout when no chord is held, so an idle Hark wakes every two seconds
/// to list and `stat` the event nodes and nothing else.
const RESCAN_MS: i32 = 2_000;

const INPUT_DIR: &str = "/dev/input";

/// Devices named with this prefix are ours (`hark-inject`'s uinput keyboard)
/// and are never read: doing so would feed our own synthesized Ctrl+V straight
/// back into the chord tracker. Deliberately the bare app name rather than the
/// full device name, so the two crates agree without sharing a constant.
const OWN_DEVICE_PREFIX: &str = "Hark";

/// All mapped evdev codes fit in one byte. Invert the watchdog's mapping at
/// compile time so each key event needs only a bounds check and an indexed read.
static EVDEV_TO_KEY: [Option<PttKeyCode>; 256] = {
    let mut table = [None; 256];
    let mut i = 0;
    while i < ALL_KEYS.len() {
        let key = ALL_KEYS[i];
        if let Some(code) = key_to_evdev(key) {
            table[code.code() as usize] = Some(key);
        }
        i += 1;
    }
    // Both Enter positions share one binding. KEY_ENTER is canonical.
    table[KeyCode::KEY_KPENTER.code() as usize] = Some(K::Enter);
    table
};

fn evdev_to_key(code: KeyCode) -> Option<PttKeyCode> {
    EVDEV_TO_KEY
        .get(usize::from(code.code()))
        .copied()
        .flatten()
}

/// The inverse of [`evdev_to_key`], for asking the kernel whether a key is
/// physically down. `None` for keys with no evdev counterpart, which is a
/// real state and not an oversight: see [`K::Oem8`] below.
const fn key_to_evdev(key: PttKeyCode) -> Option<KeyCode> {
    let code = match key {
        K::LCtrl => KeyCode::KEY_LEFTCTRL,
        K::RCtrl => KeyCode::KEY_RIGHTCTRL,
        K::LShift => KeyCode::KEY_LEFTSHIFT,
        K::RShift => KeyCode::KEY_RIGHTSHIFT,
        K::LAlt => KeyCode::KEY_LEFTALT,
        K::RAlt => KeyCode::KEY_RIGHTALT,
        K::LWin => KeyCode::KEY_LEFTMETA,
        K::RWin => KeyCode::KEY_RIGHTMETA,
        K::CapsLock => KeyCode::KEY_CAPSLOCK,
        K::NumLock => KeyCode::KEY_NUMLOCK,
        K::ScrollLock => KeyCode::KEY_SCROLLLOCK,
        // The menu key is Apps on Windows and Compose in evdev.
        K::Apps => KeyCode::KEY_COMPOSE,
        K::F1 => KeyCode::KEY_F1,
        K::F2 => KeyCode::KEY_F2,
        K::F3 => KeyCode::KEY_F3,
        K::F4 => KeyCode::KEY_F4,
        K::F5 => KeyCode::KEY_F5,
        K::F6 => KeyCode::KEY_F6,
        K::F7 => KeyCode::KEY_F7,
        K::F8 => KeyCode::KEY_F8,
        K::F9 => KeyCode::KEY_F9,
        K::F10 => KeyCode::KEY_F10,
        K::F11 => KeyCode::KEY_F11,
        K::F12 => KeyCode::KEY_F12,
        K::F13 => KeyCode::KEY_F13,
        K::F14 => KeyCode::KEY_F14,
        K::F15 => KeyCode::KEY_F15,
        K::F16 => KeyCode::KEY_F16,
        K::F17 => KeyCode::KEY_F17,
        K::F18 => KeyCode::KEY_F18,
        K::F19 => KeyCode::KEY_F19,
        K::F20 => KeyCode::KEY_F20,
        K::F21 => KeyCode::KEY_F21,
        K::F22 => KeyCode::KEY_F22,
        K::F23 => KeyCode::KEY_F23,
        K::F24 => KeyCode::KEY_F24,
        K::A => KeyCode::KEY_A,
        K::B => KeyCode::KEY_B,
        K::C => KeyCode::KEY_C,
        K::D => KeyCode::KEY_D,
        K::E => KeyCode::KEY_E,
        K::F => KeyCode::KEY_F,
        K::G => KeyCode::KEY_G,
        K::H => KeyCode::KEY_H,
        K::I => KeyCode::KEY_I,
        K::J => KeyCode::KEY_J,
        K::K => KeyCode::KEY_K,
        K::L => KeyCode::KEY_L,
        K::M => KeyCode::KEY_M,
        K::N => KeyCode::KEY_N,
        K::O => KeyCode::KEY_O,
        K::P => KeyCode::KEY_P,
        K::Q => KeyCode::KEY_Q,
        K::R => KeyCode::KEY_R,
        K::S => KeyCode::KEY_S,
        K::T => KeyCode::KEY_T,
        K::U => KeyCode::KEY_U,
        K::V => KeyCode::KEY_V,
        K::W => KeyCode::KEY_W,
        K::X => KeyCode::KEY_X,
        K::Y => KeyCode::KEY_Y,
        K::Z => KeyCode::KEY_Z,
        K::Digit0 => KeyCode::KEY_0,
        K::Digit1 => KeyCode::KEY_1,
        K::Digit2 => KeyCode::KEY_2,
        K::Digit3 => KeyCode::KEY_3,
        K::Digit4 => KeyCode::KEY_4,
        K::Digit5 => KeyCode::KEY_5,
        K::Digit6 => KeyCode::KEY_6,
        K::Digit7 => KeyCode::KEY_7,
        K::Digit8 => KeyCode::KEY_8,
        K::Digit9 => KeyCode::KEY_9,
        K::Left => KeyCode::KEY_LEFT,
        K::Right => KeyCode::KEY_RIGHT,
        K::Up => KeyCode::KEY_UP,
        K::Down => KeyCode::KEY_DOWN,
        K::Insert => KeyCode::KEY_INSERT,
        K::Delete => KeyCode::KEY_DELETE,
        K::Home => KeyCode::KEY_HOME,
        K::End => KeyCode::KEY_END,
        K::PageUp => KeyCode::KEY_PAGEUP,
        K::PageDown => KeyCode::KEY_PAGEDOWN,
        K::Tab => KeyCode::KEY_TAB,
        K::Space => KeyCode::KEY_SPACE,
        K::Enter => KeyCode::KEY_ENTER,
        K::Backspace => KeyCode::KEY_BACKSPACE,
        K::Numpad0 => KeyCode::KEY_KP0,
        K::Numpad1 => KeyCode::KEY_KP1,
        K::Numpad2 => KeyCode::KEY_KP2,
        K::Numpad3 => KeyCode::KEY_KP3,
        K::Numpad4 => KeyCode::KEY_KP4,
        K::Numpad5 => KeyCode::KEY_KP5,
        K::Numpad6 => KeyCode::KEY_KP6,
        K::Numpad7 => KeyCode::KEY_KP7,
        K::Numpad8 => KeyCode::KEY_KP8,
        K::Numpad9 => KeyCode::KEY_KP9,
        K::NumpadAdd => KeyCode::KEY_KPPLUS,
        K::NumpadSubtract => KeyCode::KEY_KPMINUS,
        K::NumpadMultiply => KeyCode::KEY_KPASTERISK,
        K::NumpadDivide => KeyCode::KEY_KPSLASH,
        K::NumpadDecimal => KeyCode::KEY_KPDOT,
        K::Equals => KeyCode::KEY_EQUAL,
        K::Comma => KeyCode::KEY_COMMA,
        K::Minus => KeyCode::KEY_MINUS,
        K::Period => KeyCode::KEY_DOT,
        K::Semicolon => KeyCode::KEY_SEMICOLON,
        K::Slash => KeyCode::KEY_SLASH,
        K::Backtick => KeyCode::KEY_GRAVE,
        K::LeftBracket => KeyCode::KEY_LEFTBRACE,
        K::Backslash => KeyCode::KEY_BACKSLASH,
        K::RightBracket => KeyCode::KEY_RIGHTBRACE,
        K::Quote => KeyCode::KEY_APOSTROPHE,
        K::Oem102 => KeyCode::KEY_102ND,
        // Windows defines VK_OEM_8 as "miscellaneous, varies by keyboard" --
        // it is a layout artifact of the Win32 virtual-key space, not a
        // physical key position, so there is nothing in the kernel's key
        // namespace it corresponds to. A chord containing it (only reachable
        // by carrying a config over from Windows) is reported unbindable
        // rather than mapped to some arbitrary neighbour that would fire on
        // the wrong key.
        K::Oem8 => return None,
    };
    Some(code)
}

/// Keys this platform cannot see, from a chord the user configured elsewhere.
/// Logged once at startup so "push-to-talk does nothing" has an answer in the
/// log instead of being a silent dead end.
fn unmappable(chord: &PttChord) -> Vec<PttKeyCode> {
    chord
        .keys()
        .iter()
        .copied()
        .filter(|k| key_to_evdev(*k).is_none())
        .collect()
}

/// Is this device one we should read? Anything exposing at least one key we
/// can map is in — which admits laptop hotkey blocks and media keyboards that
/// a stricter "does it have Q, Escape and Space" test would drop, while still
/// excluding mice, lid switches and power buttons (whose only `EV_KEY` codes
/// are `BTN_*` / `KEY_POWER`, none of them chord-capable).
fn is_chord_capable(device: &Device) -> bool {
    device
        .supported_keys()
        .is_some_and(|keys| keys.iter().any(|code| evdev_to_key(code).is_some()))
}

/// Is this the virtual keyboard `hark-inject` pastes through?
pub(crate) fn is_own_device(name: Option<&str>) -> bool {
    name.is_some_and(|n| n.starts_with(OWN_DEVICE_PREFIX))
}

/// Open one event node if it is a keyboard we should read. `Ok(None)` means it
/// opened and is not one: a mouse, or our own virtual device.
fn open_keyboard(path: &Path) -> std::io::Result<Option<Device>> {
    let device = Device::open(path)?;
    if is_own_device(device.name()) || !is_chord_capable(&device) {
        return Ok(None);
    }
    // Blocking reads would park the loop in one device's fd and starve every
    // other keyboard plus the watchdog.
    device.set_nonblocking(true).inspect_err(|e| {
        log::warn!(
            "hark-hotkey: cannot set {} non-blocking: {e}",
            path.display()
        );
    })?;
    Ok(Some(device))
}

/// Does `/dev/input` hold event nodes we were not allowed to open? That is the
/// difference between "this machine has no keyboard" (absurd) and "add
/// yourself to the `input` group" (the actual, fixable problem).
fn has_unreadable_nodes() -> bool {
    let Ok(entries) = std::fs::read_dir("/dev/input") else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with("event"))
            && Device::open(entry.path()).is_err()
    })
}

/// The permission failure, phrased as the fix. Returned rather than logged so
/// the settings UI can put it in front of the user, who is the only one who
/// can act on it.
fn permission_error() -> HotkeyError {
    HotkeyError::Install(
        "cannot read any keyboard under /dev/input. Hark needs permission to \
         watch for the push-to-talk chord: add yourself to the \"input\" group \
         (sudo usermod -aG input $USER), then log out and back in."
            .to_string(),
    )
}

/// A self-pipe, so `poll` wakes the instant teardown starts instead of after
/// the rescan timeout. The write end lives in the handle, the read end in the
/// loop's pollfd set.
#[derive(Debug)]
pub(crate) struct Stopper {
    write_fd: PipeWriter,
    stopping: Arc<AtomicBool>,
}

impl Stopper {
    /// Ask the listener thread to leave its loop. Idempotent and safe to call
    /// from any thread; a failed write only costs the loop one poll timeout.
    pub(crate) fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = (&self.write_fd).write_all(&[0]);
    }
}

enum EventSink {
    Dictation(Sender<PttEvent>),
    Shared(Sender<ShortcutEvent>),
}

impl EventSink {
    fn disconnected_after(&self, event: ShortcutEvent) -> bool {
        match (self, event) {
            (Self::Dictation(tx), ShortcutEvent::Dictation(event)) => tx.send(event).is_err(),
            (Self::Shared(tx), event) => tx.send(event).is_err(),
            _ => false,
        }
    }
}

/// Both listener entry points use the same buffered edges and release checks.
enum Mode {
    Shortcuts {
        tracker: Box<ShortcutTracker>,
        tx: EventSink,
        tap: Arc<std::sync::OnceLock<Arc<CaptureTap>>>,
    },
    /// Recording a shortcut: forward every chord-capable edge raw.
    Capture { tap: Arc<CaptureTap> },
}

impl Mode {
    fn engaged(&self) -> bool {
        match self {
            Self::Shortcuts { tracker, .. } => tracker.engaged(),
            Self::Capture { .. } => false,
        }
    }
}

pub(crate) fn spawn_listener(
    shortcuts: Shortcuts,
    tx: Sender<PttEvent>,
) -> Result<ListenerHandle, HotkeyError> {
    spawn_routed(shortcuts, EventSink::Dictation(tx))
}

pub(crate) fn spawn_shared_listener(
    shortcuts: Shortcuts,
    tx: Sender<ShortcutEvent>,
) -> Result<ListenerHandle, HotkeyError> {
    spawn_routed(shortcuts, EventSink::Shared(tx))
}

fn observed_shortcuts(mut shortcuts: Shortcuts) -> ShortcutTracker {
    if shortcuts.swallow_locks {
        log::info!(
            "hark-hotkey: hotkey.swallow_lock_keys has no effect on Linux; the kernel \
             offers no way to suppress one key without grabbing the whole device"
        );
    }
    for (label, chord) in [("push-to-talk", &shortcuts.dictation)]
        .into_iter()
        .chain(shortcuts.meeting.as_ref().map(|c| ("meeting", c)))
        .chain(shortcuts.paste_last.as_ref().map(|c| ("paste-last", c)))
    {
        for key in unmappable(chord) {
            log::warn!(
                "hark-hotkey: the {label} chord contains {key}, which has no evdev \
                 equivalent; that key cannot be part of it on Linux"
            );
        }
    }
    // Every lock press reaches the kernel, so the watchdog must check it too.
    shortcuts.swallow_locks = false;
    ShortcutTracker::watching(shortcuts)
}

fn spawn_routed(shortcuts: Shortcuts, tx: EventSink) -> Result<ListenerHandle, HotkeyError> {
    let (capture_tx, capture_rx) = mpsc::channel();
    let shared: Arc<std::sync::OnceLock<Arc<CaptureTap>>> = Arc::new(std::sync::OnceLock::new());
    let mut handle = spawn_loop(
        "hark-hotkey",
        Mode::Shortcuts {
            tracker: Box::new(observed_shortcuts(shortcuts)),
            tx,
            tap: shared.clone(),
        },
    )?;
    let tap = Arc::new(CaptureTap::new(capture_tx, handle.alive.clone()));
    let _ = shared.set(tap.clone());
    handle.tap = Some(tap);
    handle.capture_rx = Some(capture_rx);
    Ok(handle)
}

pub(crate) fn spawn_capture(tap: Arc<CaptureTap>) -> Result<ListenerHandle, HotkeyError> {
    spawn_loop("hark-hotkey-capture", Mode::Capture { tap })
}

/// Open the devices, then read them until asked to stop. Runs as the entire
/// body of the dedicated listener thread.
fn spawn_loop(thread_name: &str, mode: Mode) -> Result<ListenerHandle, HotkeyError> {
    let mut nodes = Nodes::default();
    let mut devices = Vec::new();
    // Nodes that will not open are kept for a retry rather than reported, so
    // "no devices" is indistinguishable here from "no permission"; the check
    // below separates the two.
    match evdev_nodes::list(Path::new(INPUT_DIR)) {
        Ok(listing) => {
            nodes.update(listing, &mut devices, Instant::now(), open_keyboard);
        }
        Err(e) => {
            return Err(HotkeyError::Install(format!(
                "cannot list the keyboards under {INPUT_DIR}: {e}"
            )))
        }
    }
    if devices.is_empty() {
        return Err(if has_unreadable_nodes() {
            permission_error()
        } else {
            HotkeyError::Install("no keyboard found under /dev/input".to_string())
        });
    }
    log::info!(
        "{thread_name}: watching {} keyboard device(s) via evdev",
        devices.len()
    );

    let (read_fd, write_fd) = std::io::pipe()
        .map_err(|e| HotkeyError::Install(format!("cannot create the shutdown pipe: {e}")))?;
    let stopping = Arc::new(AtomicBool::new(false));
    let alive = match &mode {
        Mode::Capture { tap } => tap.alive.clone(),
        Mode::Shortcuts { .. } => Arc::new(AtomicBool::new(true)),
    };

    let name = thread_name.to_string();
    let thread_alive = alive.clone();
    let thread_stopping = stopping.clone();
    let thread = std::thread::Builder::new()
        .name(thread_name.to_string())
        .spawn(move || {
            let _alive = AliveGuard(thread_alive);
            run(&name, mode, nodes, devices, read_fd, &thread_stopping);
            log::info!("{name}: evdev listener stopped");
        })
        .map_err(|e| HotkeyError::Install(format!("cannot spawn listener thread: {e}")))?;

    Ok(ListenerHandle {
        thread_id: 0,
        alive,
        stop: Stopper { write_fd, stopping },
        tap: None,
        capture_rx: None,
        thread: Some(thread),
    })
}

/// The listener loop. Owns every device, so the tracker needs no lock.
fn run(
    name: &str,
    mut mode: Mode,
    mut nodes: Nodes,
    mut devices: Vec<(PathBuf, Device)>,
    read_fd: PipeReader,
    stopping: &AtomicBool,
) {
    let mut last_scan = Instant::now();

    while !stopping.load(Ordering::SeqCst) {
        // The stop pipe is always fd 0 of the set, so index 0 needs no lookup.
        let mut fds = Vec::with_capacity(devices.len() + 1);
        fds.push(libc::pollfd {
            fd: read_fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        });
        for (_, device) in &devices {
            fds.push(libc::pollfd {
                fd: device.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }

        // A held chord is the only thing that needs sub-second attention.
        let timeout = if mode.engaged() {
            WATCHDOG_MS
        } else {
            RESCAN_MS
        };
        // SAFETY: `fds` is a live, correctly sized array of pollfd; every fd in
        // it is owned by this thread for the duration of the call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if ready < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == ErrorKind::Interrupted {
                continue;
            }
            log::error!("{name}: poll failed ({e}); stopping the listener");
            return;
        }
        if stopping.load(Ordering::SeqCst) {
            return;
        }

        // Keep later transitions available while replaying the batch: a live
        // key-state query may already include their releases. Device borrows
        // also end before dispatch needs the kernel state of other members.
        let mut edges: Vec<(PttKeyCode, bool)> = Vec::new();
        let mut escaped = false;
        // Skip index 0: that is the stop pipe, and the flag check above is the
        // only thing that reads it.
        read_ready(name, &mut nodes, &mut devices, &fds[1..], |device| {
            for event in device.fetch_events()? {
                if event.event_type() != EventType::KEY {
                    continue;
                }
                // 0 = release, 1 = press, 2 = auto-repeat (module docs).
                let down = match event.value() {
                    0 => false,
                    1 => true,
                    _ => continue,
                };
                let code = KeyCode::new(event.code());
                if let Some(key) = evdev_to_key(code) {
                    edges.push((key, down));
                }
                // Not a chord key. One poll's events are milliseconds apart,
                // so acting on it after their edges changes nothing.
                escaped |= down && code == KeyCode::KEY_ESC;
            }
            Ok(())
        });
        let held = |key| physically_down(&devices, key);
        if dispatch_batch(&mut mode, &edges, held) || (escaped && dispatch_escape(&mode, held)) {
            // Same contract as the Windows hook: no receiver, no reason to
            // keep reading keys for the rest of the session.
            log::warn!("{name}: listener receiver is gone; stopping");
            return;
        }

        if !mode.engaged() && last_scan.elapsed() >= Duration::from_millis(RESCAN_MS as u64) {
            last_scan = Instant::now();
            rescan(name, &mut nodes, &mut devices);
        }
    }
}

/// Drop failed descriptors before polling again. A dead fd stays ready even
/// if a replacement keyboard already occupies the same event path.
fn read_ready<D>(
    name: &str,
    nodes: &mut Nodes,
    devices: &mut Vec<(PathBuf, D)>,
    slots: &[libc::pollfd],
    mut read: impl FnMut(&mut D) -> std::io::Result<()>,
) {
    let mut slots = slots.iter();
    devices.retain_mut(|(path, device)| {
        let flags = slots.next().expect("one poll slot per device").revents;
        if flags & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) == 0 {
            if flags & libc::POLLIN == 0 {
                return true;
            }
            match read(device) {
                Ok(()) => return true,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                    return true
                }
                Err(e) => log::warn!("{name}: {} read failed ({e})", path.display()),
            }
        }
        nodes.mark_failed(path, Instant::now());
        false
    });
}

/// Replay the batch, then check for missed releases. Only a failed send
/// means the listener should exit. The tracker owns the hold state.
fn dispatch_batch(
    mode: &mut Mode,
    edges: &[(PttKeyCode, bool)],
    mut held: impl FnMut(PttKeyCode) -> bool,
) -> bool {
    let (tracker, tx, tap) = match mode {
        Mode::Shortcuts { tracker, tx, tap } => (tracker, tx, tap),
        Mode::Capture { tap } => {
            return edges.iter().any(|&(key, down)| !tap.forward(key, down));
        }
    };
    for (index, &(key, down)) in edges.iter().enumerate() {
        if tap.get().is_some_and(|t| t.forward(key, down)) {
            // A shortcut being recorded cannot also fire a dictation.
            continue;
        }
        let events =
            tracker.on_buffered_event(key, down, &edges[index + 1..], &mut held, Instant::now());
        if events
            .into_iter()
            .flatten()
            .any(|event| tx.disconnected_after(event))
        {
            return true;
        }
    }
    if !tracker.engaged() {
        return false;
    }
    // Meeting and paste state can recover silently. Only an unsuppressed
    // dictation needs an outgoing release.
    let Some(event) = tracker.resync(held, Instant::now()) else {
        return false;
    };
    log::warn!("push-to-talk release never arrived; ending the recording");
    tx.disconnected_after(event)
}

/// Report Esc, if anyone asked for it. Returns true when the receiver is gone.
fn dispatch_escape(mode: &Mode, held: impl FnMut(PttKeyCode) -> bool) -> bool {
    match mode {
        Mode::Shortcuts { tracker, tx, tap } if !tap.get().is_some_and(|t| t.armed()) => tracker
            .on_escape(held)
            .is_some_and(|event| tx.disconnected_after(event)),
        _ => false,
    }
}

fn key_is_down(state: &AttributeSetRef<KeyCode>, key: PttKeyCode) -> bool {
    key_to_evdev(key).is_some_and(|code| state.contains(code))
        || (key == K::Enter && state.contains(KeyCode::KEY_KPENTER))
}

/// Is `key` physically held on any attached keyboard? Asks the kernel for each
/// device's key state rather than trusting an accumulated view, so a release
/// lost to a VT switch or a suspend heals on the next tick.
///
/// A device that errors is treated as not holding the key: the watchdog's job
/// is to end recordings that should have ended, and an unreadable keyboard is
/// not evidence that a key is still down.
fn physically_down(devices: &[(PathBuf, Device)], key: PttKeyCode) -> bool {
    devices
        .iter()
        .any(|(_, device)| device.get_key_state().is_ok_and(|s| key_is_down(&s, key)))
}

/// Pick up keyboards plugged in since the last pass and drop the ones that
/// vanished. Opens nothing when the directory is unchanged, and keyboards that
/// stay attached keep their fd, so no buffered edge is lost to a rescan.
fn rescan(name: &str, nodes: &mut Nodes, devices: &mut Vec<(PathBuf, Device)>) {
    let listing = match evdev_nodes::list(Path::new(INPUT_DIR)) {
        Ok(listing) => listing,
        Err(e) => {
            // Keep reading what is already open; the next pass tries again.
            log::warn!("{name}: cannot list {INPUT_DIR} ({e})");
            return;
        }
    };
    let before = devices.len();
    if nodes.update(listing, devices, Instant::now(), open_keyboard) {
        log::info!(
            "{name}: keyboard set changed ({before} -> {})",
            devices.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_signals_the_loop_and_wakes_its_poll() {
        use std::io::Read;

        let (mut reader, write_fd) = std::io::pipe().unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let stopper = Stopper {
            write_fd,
            stopping: stopping.clone(),
        };
        stopper.stop();
        assert!(stopping.load(Ordering::SeqCst));
        // Close the writer first so a missing wake byte fails at EOF.
        drop(stopper);
        reader.read_exact(&mut [0]).unwrap();
    }

    #[test]
    fn standalone_capture_counts_raw_edges_and_owner_drop_retires_the_tap() {
        let (tx, rx) = mpsc::channel();
        let tap = CaptureTap::standalone(tx);
        let mut mode = Mode::Capture { tap: tap.clone() };
        let (_reader, write_fd) = std::io::pipe().unwrap();
        let handle = ListenerHandle {
            thread_id: 0,
            alive: tap.alive.clone(),
            stop: Stopper {
                write_fd,
                stopping: Arc::new(AtomicBool::new(false)),
            },
            thread: None,
            tap: Some(tap.clone()),
            capture_rx: None,
        };
        let edges = [(K::LCtrl, true), (K::LCtrl, false)];
        assert!(!dispatch_batch(&mut mode, &edges, |_| false));
        assert_eq!(
            rx.try_iter().map(|e| (e.key, e.down)).collect::<Vec<_>>(),
            edges
        );
        assert_eq!(
            handle.capture_counts(),
            crate::CaptureCounts { hook: 2, polled: 0 }
        );
        assert!(tap.scanning(0));
        drop(handle);
        assert!(tap.retired());
        assert!(!tap.scanning(0));
        assert!(!tap.forward(K::F12, true));
    }

    fn mode(ptt: &str, meeting: Option<&str>, paste: Option<&str>, tx: EventSink) -> Mode {
        Mode::Shortcuts {
            tracker: Box::new(observed_shortcuts(Shortcuts {
                dictation: PttChord::parse(ptt).unwrap(),
                swallow_locks: true,
                meeting: meeting.map(|m| PttChord::parse(m).unwrap()),
                paste_last: paste.map(|p| PttChord::parse(p).unwrap()),
                edit: None,
                escape: true,
            })),
            tx,
            tap: Arc::new(std::sync::OnceLock::new()),
        }
    }

    #[test]
    fn shared_dispatch_preserves_complete_shortcuts_before_polling_released_keys() {
        let (tx, rx) = mpsc::channel();
        let mut mode = mode("LCtrl+F12", Some("LCtrl+F11"), None, EventSink::Shared(tx));
        let edges = [
            (K::LCtrl, true),
            (K::F12, true),
            (K::F11, true),
            (K::LCtrl, false),
            (K::F12, false),
            (K::F11, false),
        ];
        // The live poll sees every key released after a complete tap.
        assert!(!dispatch_batch(&mut mode, &edges, |_| false));
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                ShortcutEvent::Dictation(PttEvent::Down),
                ShortcutEvent::MeetingToggle,
                ShortcutEvent::Dictation(PttEvent::Up),
            ]
        );
        assert!(!mode.engaged());
        assert!(!dispatch_batch(&mut mode, &[], |_| false));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn escape_reaches_the_shared_listener_but_not_a_recorder() {
        let (tx, rx) = mpsc::channel();
        let shared = mode("LCtrl+F12", None, None, EventSink::Shared(tx));
        assert!(!dispatch_escape(&shared, |_| false));
        assert_eq!(rx.try_recv(), Ok(ShortcutEvent::Escape));
        assert!(!dispatch_escape(&shared, |key| key == K::LCtrl));
        assert!(rx.try_recv().is_err());

        let Mode::Shortcuts { tap, .. } = &shared else {
            unreachable!()
        };
        let (capture_tx, _capture_rx) = mpsc::channel();
        assert!(tap.set(CaptureTap::standalone(capture_tx)).is_ok());
        assert!(!dispatch_escape(&shared, |_| false));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn unplugging_the_keyboard_mid_hold_ends_the_hold_and_frees_the_rescan() {
        let (ptt_tx, ptt_rx) = mpsc::channel();
        let (shared_tx, shared_rx) = mpsc::channel();
        for tx in [EventSink::Dictation(ptt_tx), EventSink::Shared(shared_tx)] {
            let mut mode = mode("LCtrl+LWin", None, None, tx);
            let edges = [(K::LCtrl, true), (K::LWin, true)];
            assert!(!dispatch_batch(&mut mode, &edges, |_| true));
            assert!(mode.engaged());
            // Unplugging leaves no keyboard to report a release.
            assert!(!dispatch_batch(&mut mode, &[], |_| false));
            assert!(!mode.engaged());
        }
        assert_eq!(
            ptt_rx.try_iter().collect::<Vec<_>>(),
            [PttEvent::Down, PttEvent::UpMissed]
        );
        assert_eq!(
            shared_rx.try_iter().collect::<Vec<_>>(),
            [
                ShortcutEvent::Dictation(PttEvent::Down),
                ShortcutEvent::Dictation(PttEvent::UpMissed),
            ]
        );
    }

    #[test]
    fn losing_the_lock_keyboard_ends_dictation_while_ctrl_is_still_held() {
        let (tx, rx) = mpsc::channel();
        let mut mode = mode("RCtrl+CapsLock", None, None, EventSink::Shared(tx));
        let edges = [(K::RCtrl, true), (K::CapsLock, true)];
        assert!(!dispatch_batch(&mut mode, &edges, |_| true));
        assert!(mode.engaged());
        assert!(!dispatch_batch(&mut mode, &[], |k| k == K::RCtrl));
        assert!(!mode.engaged());
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                ShortcutEvent::Dictation(PttEvent::Down),
                ShortcutEvent::Dictation(PttEvent::UpMissed),
            ]
        );
    }

    #[test]
    fn watchdog_reports_a_disconnected_dictation_receiver() {
        let (tx, rx) = mpsc::channel();
        let mut mode = mode("RCtrl+ScrollLock", None, None, EventSink::Dictation(tx));
        let edges = [(K::RCtrl, true), (K::ScrollLock, true)];
        assert!(!dispatch_batch(&mut mode, &edges, |_| true));
        assert_eq!(rx.try_recv().unwrap(), PttEvent::Down);
        drop(rx);
        assert!(dispatch_batch(&mut mode, &[], |k| k == K::RCtrl));
        assert!(!mode.engaged());
    }

    #[test]
    fn capture_bypasses_the_tracker_and_a_stale_modifier_cannot_start_a_hold() {
        let (tx, rx) = mpsc::channel();
        let mut mode = mode("RCtrl+Enter", None, None, EventSink::Dictation(tx));
        let (capture_tx, captured) = mpsc::channel();
        let recorder = Arc::new(CaptureTap::new(capture_tx, Arc::new(AtomicBool::new(true))));
        recorder.on.store(true, Ordering::Relaxed);
        let Mode::Shortcuts { tap, .. } = &mode else {
            unreachable!()
        };
        assert!(tap.set(recorder.clone()).is_ok());
        let edges = [(K::RCtrl, true), (K::Enter, true)];
        assert!(!dispatch_batch(&mut mode, &edges, |_| true));
        assert_eq!(
            captured
                .try_iter()
                .map(|e| (e.key, e.down))
                .collect::<Vec<_>>(),
            edges
        );
        recorder.on.store(false, Ordering::Relaxed);
        // Ctrl disappeared between batches. Enter alone must not engage.
        assert!(!dispatch_batch(&mut mode, &edges[..1], |_| true));
        assert!(!dispatch_batch(&mut mode, &edges[1..], |k| k == K::Enter));
        assert!(!mode.engaged());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn watchdog_tracks_remaining_holds_and_disarms_after_silent_recovery() {
        let (tx, rx) = mpsc::channel();
        let mut mode = mode(
            "F12",
            Some("F11"),
            Some("F12+LCtrl+F10"),
            EventSink::Shared(tx),
        );
        let edges = [K::F12, K::F11, K::LCtrl, K::F10].map(|key| (key, true));
        assert!(!dispatch_batch(&mut mode, &edges, |_| true));
        assert!(!dispatch_batch(&mut mode, &[], |k| k == K::LCtrl));
        assert!(mode.engaged(), "paste still pending");
        assert!(!dispatch_batch(&mut mode, &[], |_| false));
        assert!(!mode.engaged());
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                ShortcutEvent::Dictation(PttEvent::Down),
                ShortcutEvent::MeetingToggle,
                ShortcutEvent::Dictation(PttEvent::Cancel),
            ]
        );
    }

    #[test]
    fn disjoint_paste_during_dictation_does_not_cancel_or_stay_pending() {
        let (tx, rx) = mpsc::channel();
        let mut mode = mode("F12", Some("F11"), Some("LCtrl+F10"), EventSink::Shared(tx));
        let edges = [K::F12, K::F11, K::LCtrl, K::F10].map(|key| (key, true));
        assert!(!dispatch_batch(&mut mode, &edges, |_| true));
        assert!(!dispatch_batch(&mut mode, &[], |k| k == K::LCtrl));
        assert!(!mode.engaged());
        assert!(!dispatch_batch(&mut mode, &[(K::LCtrl, false)], |_| false));
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                ShortcutEvent::Dictation(PttEvent::Down),
                ShortcutEvent::MeetingToggle,
                ShortcutEvent::Dictation(PttEvent::UpMissed),
            ]
        );
    }

    #[test]
    fn rescan_reopens_reused_paths_and_preserves_live_keyboards() {
        let slot = |revents| libc::pollfd {
            fd: -1,
            events: libc::POLLIN,
            revents,
        };
        for failure in [
            libc::POLLHUP,
            libc::POLLERR,
            libc::POLLNVAL,
            libc::POLLHUP | libc::POLLIN,
        ] {
            let mut nodes = Nodes::default();
            let mut devices = Vec::new();
            let listing = || {
                [("event0", 1), ("event1", 2)]
                    .map(|(path, ino)| {
                        (
                            PathBuf::from(path),
                            evdev_nodes::Stamp {
                                ino,
                                rdev: ino,
                                mode: 0,
                                ctime: (0, 0),
                            },
                        )
                    })
                    .to_vec()
            };
            nodes.update(listing(), &mut devices, Instant::now(), |path| {
                Ok(Some(if path == Path::new("event0") { 1 } else { 2 }))
            });
            read_ready(
                "test",
                &mut nodes,
                &mut devices,
                &[slot(failure), slot(libc::POLLIN)],
                |id| {
                    assert_eq!(*id, 2);
                    Ok(())
                },
            );
            assert_eq!(devices, [("event1".into(), 2)]);
            // Even if the replacement has the same stamp, the listener
            // must have told the node cache that this path needs a retry.
            nodes.update(
                listing(),
                &mut devices,
                Instant::now() + Duration::from_secs(2),
                |path| {
                    assert_eq!(path, Path::new("event0"));
                    Ok(Some(3))
                },
            );
            assert_eq!(devices, [("event1".into(), 2), ("event0".into(), 3)]);
        }
    }

    #[test]
    fn only_permanent_read_errors_drop_a_keyboard() {
        let mut devices = vec![
            ("event0".into(), libc::EAGAIN),
            ("event1".into(), libc::ENODEV),
            ("event2".into(), libc::EINTR),
        ];
        let ready = libc::pollfd {
            fd: -1,
            events: libc::POLLIN,
            revents: libc::POLLIN,
        };
        read_ready(
            "test",
            &mut Nodes::default(),
            &mut devices,
            &[ready; 3],
            |errno| Err(std::io::Error::from_raw_os_error(*errno)),
        );
        assert_eq!(
            devices,
            [
                ("event0".into(), libc::EAGAIN),
                ("event2".into(), libc::EINTR)
            ]
        );
    }

    #[test]
    fn evdev_mapping_covers_the_default_chord() {
        assert_eq!(
            evdev_to_key(KeyCode::KEY_LEFTCTRL),
            Some(PttKeyCode::LCtrl),
            "the default chord's Ctrl must map"
        );
        assert_eq!(
            evdev_to_key(KeyCode::KEY_LEFTMETA),
            Some(PttKeyCode::LWin),
            "evdev calls the Windows/Super key META"
        );
        assert_eq!(evdev_to_key(KeyCode::KEY_RIGHTMETA), Some(PttKeyCode::RWin));
        assert_eq!(evdev_to_key(KeyCode::KEY_COMPOSE), Some(PttKeyCode::Apps));
        assert_eq!(evdev_to_key(KeyCode::KEY_102ND), Some(PttKeyCode::Oem102));
        assert_eq!(
            evdev_to_key(KeyCode::KEY_KPASTERISK),
            Some(PttKeyCode::NumpadMultiply)
        );
        assert_eq!(
            evdev_to_key(KeyCode::KEY_KPSLASH),
            Some(PttKeyCode::NumpadDivide)
        );
    }

    #[test]
    fn evdev_mapping_round_trips_for_every_mappable_key() {
        // The watchdog resolves every chord member through key_to_evdev, so a
        // mismatch anywhere invents a press or loses a release for that key.
        for key in ALL_KEYS {
            let Some(code) = key_to_evdev(key) else {
                continue;
            };
            assert_eq!(evdev_to_key(code), Some(key), "{key}");
        }
    }

    #[test]
    fn exactly_one_key_has_no_evdev_counterpart() {
        // Pinned deliberately: if a future edit maps Oem8 to some neighbouring
        // code, or drops another key's mapping by accident, this fails rather
        // than letting push-to-talk go quietly deaf on that key.
        let unmapped: Vec<_> = ALL_KEYS
            .into_iter()
            .filter(|k| key_to_evdev(*k).is_none())
            .collect();
        assert_eq!(unmapped, vec![PttKeyCode::Oem8]);
    }

    #[test]
    fn numpad_enter_folds_into_enter() {
        // The enum has one Enter by design (keycode.rs: one variant per
        // virtual key, never finer), so both physical keys must reach it --
        // otherwise a chord bound to Enter would ignore the numpad one.
        assert_eq!(evdev_to_key(KeyCode::KEY_KPENTER), Some(PttKeyCode::Enter));
        assert_eq!(evdev_to_key(KeyCode::KEY_ENTER), Some(PttKeyCode::Enter));
        assert_eq!(key_to_evdev(PttKeyCode::Enter), Some(KeyCode::KEY_ENTER));
    }

    #[test]
    fn either_enter_position_can_start_and_sustain_a_hold() {
        let ctrl = KeyCode::KEY_RIGHTCTRL;
        for (code, presses) in [
            (KeyCode::KEY_ENTER, [KeyCode::KEY_ENTER, ctrl]),
            (KeyCode::KEY_KPENTER, [KeyCode::KEY_KPENTER, ctrl]),
            (KeyCode::KEY_KPENTER, [ctrl, KeyCode::KEY_KPENTER]),
        ] {
            let (tx, rx) = mpsc::channel();
            let mut mode = mode("RCtrl+Enter", None, None, EventSink::Shared(tx));
            let mut state = evdev::AttributeSet::new();
            for press in presses {
                state.insert(press);
                let edge = (evdev_to_key(press).unwrap(), true);
                assert!(!dispatch_batch(&mut mode, &[edge], |k| key_is_down(
                    &state, k
                )));
            }
            assert_eq!(
                rx.try_recv().unwrap(),
                ShortcutEvent::Dictation(PttEvent::Down)
            );
            assert!(!dispatch_batch(&mut mode, &[], |k| key_is_down(&state, k)));
            assert!(mode.engaged());
            state.remove(code);
            assert!(!dispatch_batch(&mut mode, &[], |k| key_is_down(&state, k)));
            assert_eq!(
                rx.try_recv().unwrap(),
                ShortcutEvent::Dictation(PttEvent::UpMissed)
            );
            assert!(!mode.engaged());
        }
    }

    #[test]
    fn evdev_mapping_ignores_what_is_not_a_chord_key() {
        // Same exclusions the Windows table makes, for the same reasons.
        assert_eq!(evdev_to_key(KeyCode::KEY_ESC), None); // cancels a recording
        assert_eq!(evdev_to_key(KeyCode::KEY_SYSRQ), None); // PrintScreen
        assert_eq!(evdev_to_key(KeyCode::KEY_PAUSE), None);
        assert_eq!(evdev_to_key(KeyCode::KEY_MUTE), None); // and the media keys
        assert_eq!(evdev_to_key(KeyCode::BTN_LEFT), None); // a mouse button
                                                           // A high code must not alias the keyboard key in its low byte.
        assert_eq!(
            evdev_to_key(KeyCode::new(0x100 + KeyCode::KEY_A.code())),
            None
        );
    }

    #[test]
    fn unmappable_reports_only_the_chord_keys_that_are_missing() {
        let ok = PttChord::from_keys(vec![PttKeyCode::LCtrl, PttKeyCode::LWin]);
        assert!(unmappable(&ok).is_empty());

        let carried_from_windows = PttChord::from_keys(vec![PttKeyCode::LCtrl, PttKeyCode::Oem8]);
        assert_eq!(unmappable(&carried_from_windows), vec![PttKeyCode::Oem8]);
    }

    #[test]
    fn our_own_virtual_keyboard_is_filtered_out() {
        // The paste device hark-inject creates is named "Hark Virtual
        // Keyboard". Reading it back would feed our own synthesized Ctrl+V
        // into the tracker, which on a Ctrl-containing chord is a dictation
        // loop that never stops.
        assert!(is_own_device(Some("Hark Virtual Keyboard")));
        assert!(!is_own_device(Some("AT Translated Set 2 keyboard")));
        assert!(!is_own_device(None));
    }
}
