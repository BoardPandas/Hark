//! Linux / non-Windows/macOS clipboard backend. Wayland data transfers
//! bypass arboard's unbounded pipe reads.
//!
//! Preserves file lists, HTML+text, plain text, or empty state, and marks
//! restores with `exclude_from_history` on Linux (`x-kde-passwordManagerHint`)
//! so clipboard managers do not duplicate the restored entry. Linux image
//! offers stay with their original owner, including mixed image/text copies.

#[cfg(target_os = "linux")]
mod offer;
#[cfg(target_os = "linux")]
mod wayland;

use crate::clipboard::{BackendError, ClipboardAccess, SnapshotOutcome};
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::sync::{Mutex, OnceLock};

// Once initialized, None means shutdown has started. A late restore by a
// worker that outlived its shutdown grace cannot install a new static handle.
#[cfg(target_os = "linux")]
static X11_OWNER: OnceLock<Mutex<Option<arboard::Clipboard>>> = OnceLock::new();

/// Release the X11 selection server at process shutdown, after the UI and
/// dictation workers have stopped. arboard's final handle tells a clipboard
/// manager to save an ordinary copy, or releases an excluded restore instead.
#[cfg(target_os = "linux")]
pub fn release_x11_clipboard() {
    let owner = X11_OWNER
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .take();
    let Some(owner) = owner else { return };

    // arboard allows 100 ms for SAVE_TARGETS but also joins its X11 server
    // thread. A stuck display server must not hold up process exit forever.
    let (tx, rx) = std::sync::mpsc::channel();
    let result = std::thread::Builder::new()
        .name("hark-clipboard-exit".into())
        .spawn(move || {
            drop(owner);
            let _ = tx.send(());
        });
    if let Err(error) = result {
        log::warn!("could not start clipboard shutdown: {error}");
    } else if let Err(error) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
        log::warn!("clipboard shutdown did not complete: {error}");
    }
}

pub(crate) enum ArboardSnapshot {
    #[cfg(target_os = "linux")]
    Wayland(wayland::Snapshot),
    FileList(Vec<PathBuf>),
    Html {
        html: String,
        alt: Option<String>,
    },
    Text(String),
}

/// Held while the focused app answers the copy chord. Not an empty clipboard:
/// some clipboard managers refill one with its last entry, which would then
/// read as the selection.
#[cfg(target_os = "linux")]
const PLACEHOLDER: &str = "Hark is reading the selected text";

pub(crate) struct ArboardClipboard {
    inner: arboard::Clipboard,
    #[cfg(target_os = "linux")]
    wayland_seat: offer::WaylandSeat,
    #[cfg(target_os = "linux")]
    original: Option<offer::Offer>,
    #[cfg(target_os = "linux")]
    verified: Option<offer::Offer>,
}

impl ArboardClipboard {
    pub(crate) fn new() -> Result<Self, BackendError> {
        arboard::Clipboard::new()
            .map(|inner| Self {
                inner,
                #[cfg(target_os = "linux")]
                wayland_seat: offer::WaylandSeat::default(),
                #[cfg(target_os = "linux")]
                original: None,
                #[cfg(target_os = "linux")]
                verified: None,
            })
            .map_err(map_error)
    }

    /// The user could have copied an image while we fetched the snapshot.
    #[cfg(target_os = "linux")]
    fn check_unchanged(&mut self) -> Result<(), BackendError> {
        if offer::current(&mut self.wayland_seat)? != self.original {
            return Err(BackendError::Other(
                "clipboard changed during snapshot".into(),
            ));
        }
        Ok(())
    }
}

fn map_error(e: arboard::Error) -> BackendError {
    match e {
        arboard::Error::ClipboardOccupied => BackendError::Occupied,
        arboard::Error::ContentNotAvailable => BackendError::ContentNotAvailable,
        other => BackendError::Other(other.to_string()),
    }
}

impl ClipboardAccess for ArboardClipboard {
    type Snapshot = ArboardSnapshot;
    type Token = ();

    fn snapshot(&mut self) -> Result<SnapshotOutcome<ArboardSnapshot>, BackendError> {
        #[cfg(target_os = "linux")]
        {
            self.original = offer::current(&mut self.wayland_seat)?;
            let Some(original) = &self.original else {
                return Ok(SnapshotOutcome::Empty);
            };
            if !original.capturable() {
                return Ok(SnapshotOutcome::Uncapturable);
            }
            if self.wayland_seat.uses_data_control() {
                return wayland::snapshot(original)
                    .map(|saved| SnapshotOutcome::Saved(ArboardSnapshot::Wayland(saved)));
            }
        }

        match self.inner.get().file_list() {
            Ok(files) if !files.is_empty() => {
                return Ok(SnapshotOutcome::Saved(ArboardSnapshot::FileList(files)));
            }
            Ok(_) | Err(arboard::Error::ContentNotAvailable) => {}
            Err(e) => return Err(map_error(e)),
        }

        let html = match self.inner.get().html() {
            Ok(h) => Some(h),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(e) => return Err(map_error(e)),
        };

        let text = match self.inner.get_text() {
            Ok(t) => Some(t),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(e) => return Err(map_error(e)),
        };

        match (html, text) {
            (Some(html), alt) => Ok(SnapshotOutcome::Saved(ArboardSnapshot::Html { html, alt })),
            (None, Some(text)) => Ok(SnapshotOutcome::Saved(ArboardSnapshot::Text(text))),
            #[cfg(target_os = "linux")]
            (None, None) => Ok(SnapshotOutcome::Uncapturable),
            #[cfg(not(target_os = "linux"))]
            (None, None) => Ok(SnapshotOutcome::Empty),
        }
    }

    fn set_text(
        &mut self,
        text: &str,
        _saved: Option<&ArboardSnapshot>,
    ) -> Result<Option<()>, BackendError> {
        #[cfg(target_os = "linux")]
        self.check_unchanged()?;
        #[cfg(target_os = "linux")]
        if self.wayland_seat.uses_data_control() {
            return wayland::set_text(text).map(|()| None);
        }
        self.inner.set_text(text).map(|()| None).map_err(map_error)
    }

    fn get_text(&mut self) -> Result<String, BackendError> {
        #[cfg(target_os = "linux")]
        let text = if self.wayland_seat.uses_data_control() {
            wayland::get_text()?
        } else {
            self.inner.get_text().map_err(map_error)?
        };
        #[cfg(not(target_os = "linux"))]
        let text = self.inner.get_text().map_err(map_error)?;

        #[cfg(target_os = "linux")]
        {
            // The first read verifies the write. On the restore read even the
            // same text can be a new copy with an image or a new X11 owner.
            let now =
                offer::current(&mut self.wayland_seat)?.ok_or(BackendError::ContentNotAvailable)?;
            if !now.matches_temporary(self.verified.as_ref()) {
                return Err(BackendError::ContentNotAvailable);
            }
            self.verified = Some(now);
        }
        Ok(text)
    }

    fn current_token(&mut self) -> Option<()> {
        None
    }

    fn restore(&mut self, snapshot: &ArboardSnapshot) -> Result<(), BackendError> {
        #[cfg(target_os = "linux")]
        use arboard::SetExtLinux as _;

        // arboard X11 handles share an in-process selection server. Dropping
        // the last one clears a history-excluded restore, even if a clipboard
        // manager is running. Keep one server handle independently of any UI.
        #[cfg(target_os = "linux")]
        if !matches!(snapshot, ArboardSnapshot::Wayland(_)) && X11_OWNER.get().is_none() {
            let owner = arboard::Clipboard::new().map_err(map_error)?;
            let _ = X11_OWNER.set(Mutex::new(Some(owner)));
        }

        let set = self.inner.set();
        #[cfg(target_os = "linux")]
        let set = set.exclude_from_history();
        match snapshot {
            #[cfg(target_os = "linux")]
            ArboardSnapshot::Wayland(saved) => return wayland::restore(saved),
            ArboardSnapshot::FileList(files) => set.file_list(files),
            ArboardSnapshot::Html { html, alt } => set.html(html.as_str(), alt.as_deref()),
            ArboardSnapshot::Text(text) => set.text(text),
        }
        .map_err(map_error)
    }

    fn clear(&mut self) -> Result<(), BackendError> {
        #[cfg(target_os = "linux")]
        if self.wayland_seat.uses_data_control() {
            return wayland::clear();
        }
        self.inner.clear().map_err(map_error)
    }

    #[cfg(target_os = "linux")]
    fn make_room(&mut self) -> Result<(), BackendError> {
        use arboard::SetExtLinux as _;

        self.check_unchanged()?;
        if self.wayland_seat.uses_data_control() {
            return wayland::restore(&vec![("text/plain".into(), PLACEHOLDER.into())]);
        }
        let set = self.inner.set().exclude_from_history();
        set.text(PLACEHOLDER).map_err(map_error)
    }

    #[cfg(target_os = "linux")]
    fn copied_text(&mut self) -> Result<String, BackendError> {
        let text = if self.wayland_seat.uses_data_control() {
            wayland::get_text()?
        } else {
            self.inner.get_text().map_err(map_error)?
        };
        if text == PLACEHOLDER {
            return Err(BackendError::ContentNotAvailable);
        }
        Ok(text)
    }
}

#[cfg(all(test, target_os = "linux"))]
fn isolated_x11_child(name: &str) -> bool {
    use std::process::Command;

    // Never open the caller's display. Run only this test in a fresh process
    // without any other arboard handles that could mask a lost selection.
    if std::env::var("HARK_XVFB_PID").ok() != Some(std::process::id().to_string()) {
        let help = match Command::new("xvfb-run").arg("--help").output() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("Xvfb not installed, skipping isolated X11 test");
                return false;
            }
            result => result.unwrap(),
        };
        // Older xvfb-run scripts pick a free display before launching Xvfb.
        // Serialize those starts so two tests cannot choose the same number.
        static LEGACY_DISPLAY: Mutex<()> = Mutex::new(());
        let mut runner = Command::new("xvfb-run");
        let _guard = if String::from_utf8_lossy(&help.stdout).contains("--auto-display") {
            runner.args(["-d", "-w", "0"]);
            None
        } else {
            runner.arg("-a");
            Some(LEGACY_DISPLAY.lock().unwrap())
        };
        let child = runner
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("XAUTHORITY")
            .args(["sh", "-c", r#"export HARK_XVFB_PID=$$; exec "$@""#, "sh"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && stdout.contains(name),
            "{stdout}\n{}",
            String::from_utf8_lossy(&child.stderr)
        );
        return false;
    }
    assert!(std::env::var_os("WAYLAND_DISPLAY").is_none());
    assert!(std::env::var("DISPLAY").unwrap().starts_with(':'));
    true
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn x11_restore_outlives_the_injector_handle() {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;

    if !isolated_x11_child("clipboard_arboard::x11_restore_outlives_the_injector_handle") {
        return;
    }
    let (conn, _, _, selection) = x11_manager();
    let owner = || {
        conn.get_selection_owner(selection)
            .unwrap()
            .reply()
            .unwrap()
            .owner
    };
    {
        let mut clipboard = ArboardClipboard::new().unwrap();
        clipboard
            .restore(&ArboardSnapshot::Text("previous".into()))
            .unwrap();
    }
    let mut reader = arboard::Clipboard::new().unwrap();
    assert_eq!(reader.get_text().unwrap(), "previous");
    drop(reader);
    assert_ne!(owner(), x11rb::NONE);
    crate::release_x11_clipboard();
    assert_eq!(owner(), x11rb::NONE);
    // Excluded restores must never be sent to the clipboard manager.
    assert!(conn.poll_for_event().unwrap().is_none());
}

#[cfg(all(test, target_os = "linux"))]
fn x11_manager() -> (x11rb::rust_connection::RustConnection, u32, u32, u32) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, WindowClass};

    let (conn, screen) = x11rb::connect(None).unwrap();
    let atom = |name| conn.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let manager = atom(b"CLIPBOARD_MANAGER");
    let clipboard = atom(b"CLIPBOARD");
    let window = conn.generate_id().unwrap();
    conn.create_window(
        0,
        window,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new(),
    )
    .unwrap();
    conn.set_selection_owner(window, manager, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    (conn, window, manager, clipboard)
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn x11_shutdown_hands_a_later_copy_to_the_manager() {
    use std::time::{Duration, Instant};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        ConnectionExt, EventMask, SelectionNotifyEvent, SELECTION_NOTIFY_EVENT,
    };
    use x11rb::protocol::Event;

    if !isolated_x11_child("clipboard_arboard::x11_shutdown_hands_a_later_copy_to_the_manager") {
        return;
    }
    let (conn, window, manager, clipboard) = x11_manager();
    let atom = |name| conn.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let save = atom(b"SAVE_TARGETS");
    let utf8 = atom(b"UTF8_STRING");

    // egui holds its own handle across a dictation, then History copies a
    // normal selection before the UI closes and the application shuts down.
    let mut ui = arboard::Clipboard::new().unwrap();
    ArboardClipboard::new()
        .unwrap()
        .restore(&ArboardSnapshot::Text("excluded".into()))
        .unwrap();
    ui.set_text("ordinary copy").unwrap();
    drop(ui);
    let release = std::thread::spawn(crate::release_x11_clipboard);
    let next = || {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(event) = conn.poll_for_event().unwrap() {
                return event;
            }
            assert!(
                Instant::now() < deadline,
                "missing clipboard manager handoff"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let Event::SelectionRequest(request) = next() else {
        panic!("expected a SAVE_TARGETS request");
    };
    assert_eq!((request.selection, request.target), (manager, save));
    conn.convert_selection(window, clipboard, utf8, utf8, x11rb::CURRENT_TIME)
        .unwrap();
    conn.flush().unwrap();
    let Event::SelectionNotify(notify) = next() else {
        panic!("expected the ordinary selection");
    };
    assert_eq!(notify.property, utf8);
    let data = conn
        .get_property(true, window, utf8, utf8, 0, 32)
        .unwrap()
        .reply()
        .unwrap();
    assert_eq!(data.value, b"ordinary copy");
    conn.set_selection_owner(window, clipboard, x11rb::CURRENT_TIME)
        .unwrap();
    conn.send_event(
        false,
        request.requestor,
        EventMask::NO_EVENT,
        SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: manager,
            target: save,
            property: request.property,
        },
    )
    .unwrap();
    conn.flush().unwrap();
    release.join().unwrap();
    assert_eq!(
        conn.get_selection_owner(clipboard)
            .unwrap()
            .reply()
            .unwrap()
            .owner,
        window
    );
}
