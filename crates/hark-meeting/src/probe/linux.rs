//! Linux probe for [`crate::detect`]: who holds the microphone right now,
//! which processes own a meeting-titled window, and the process list for
//! resolving a loopback target. Glue only; the decisions are in `detect`.
//! Verify live facts with `examples/detect_smoke.rs`. The shared PipeWire
//! timeout and disconnect tests live in `hark-audio`'s loopback module.
//!
//! Microphone use comes from PipeWire's graph: an application holding the mic
//! open is a `Stream/Input/Audio` node, and it exists exactly as long as the
//! app keeps the mic — the same lifetime an active Core Audio capture session
//! expresses on Windows. Apps reach PipeWire through the session manager
//! (directly or via `pipewire-pulse`), and their nodes carry
//! `application.process.binary` and `application.process.id` in the node's
//! info props — the registry's global props filter `application.*` (measured;
//! see `hark-audio`'s loopback), so each capture node is bound and read.
//! Hark's own streams (and its cpal/ALSA capture, which never enters the
//! graph) never count. A snapshot costs one short-lived connection and two
//! roundtrips, a few milliseconds against the 2 s poll.
//!
//! Window titles are read to test for a meeting marker and never stored,
//! returned or logged. Under X11 they come from `_NET_WM_NAME` plus
//! `_NET_WM_PID`; Wayland has no universal toplevel API, so there the probe
//! reports no titles and browser-held-mic detection stays off (native clients
//! detect everywhere) — a documented platform difference, not a silent gap.

use crate::detect::{MicApp, MicUse, Proc, Snapshot, BROWSERS};
use hark_audio::loopback::roundtrip;
use pipewire::{core::CoreRc, main_loop::MainLoopRc, registry::RegistryRc};
use std::cell::RefCell;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt;

#[path = "watch_linux.rs"]
mod watch;
#[path = "linux_windows.rs"]
mod windows;
pub use watch::ChangeWatcher;

pub(super) fn snapshot() -> io::Result<Snapshot> {
    let users = mic_users()?;
    let browser_in_use = users
        .iter()
        .any(|u| u.in_use && BROWSERS.contains(&u.app.id().as_str()));
    let meeting_windows = if browser_in_use {
        meeting_window_exes()
    } else {
        Vec::new()
    };
    Ok(Snapshot {
        users,
        meeting_windows,
    })
}

/// Keep both alive for the snapshot. Rust drops fields in declaration order,
/// so the listener unregisters while its native node still exists.
struct BoundNode {
    _listener: pipewire::node::NodeListener,
    _node: pipewire::node::Node,
}

fn connect() -> io::Result<(MainLoopRc, CoreRc, RegistryRc)> {
    pipewire::init();
    let err = |what: &str, e: pipewire::Error| io::Error::other(format!("{what}: {e}"));
    let mainloop = MainLoopRc::new(None).map_err(|e| err("cannot create the PipeWire loop", e))?;
    let context = pipewire::context::ContextRc::new(&mainloop, None)
        .map_err(|e| err("cannot create the PipeWire context", e))?;
    let core = context
        .connect_rc(None)
        .map_err(|e| err("cannot connect to PipeWire", e))?;
    let registry = core
        .get_registry_rc()
        .map_err(|e| err("cannot get the registry", e))?;
    Ok((mainloop, core, registry))
}

fn mic_app(
    pid: &str,
    binary: &str,
    node_name: &str,
    self_pid: &str,
    self_binary: Option<&str>,
) -> Option<MicApp> {
    // Hark's own loopback captures are Stream/Input nodes too.
    if pid == self_pid || (!binary.is_empty() && binary.rsplit('/').next() == self_binary) {
        return None;
    }
    // Protocol-native clients may only have a session-manager node name.
    let name = if binary.is_empty() { node_name } else { binary };
    (!name.is_empty()).then(|| MicApp::Desktop(name.to_owned()))
}

/// One app's open microphone: a live `Stream/Input/Audio` node.
fn mic_users() -> io::Result<Vec<MicUse>> {
    let (mainloop, core, registry) = connect()?;

    // The bound nodes' info events carry the owning app; the users list is
    // filled as they arrive during the roundtrips below.
    let users: Rc<RefCell<Vec<MicUse>>> = Rc::new(RefCell::new(Vec::new()));
    let registry_weak = registry.downgrade();
    let held = Rc::new(RefCell::new(Vec::new()));

    let sink_users = users.clone();
    let sink_held = held.clone();
    let self_pid = std::process::id().to_string();
    let self_binary = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().and_then(|n| n.to_str().map(str::to_string)));
    let _reg_l = registry
        .add_listener_local()
        .global(move |obj| {
            if obj.type_ != pipewire::types::ObjectType::Node {
                return;
            }
            let props = obj.props.as_ref();
            let get = |k: &str| props.and_then(|p| p.get(k)).unwrap_or("").to_string();
            if get("media.class") != "Stream/Input/Audio" {
                return;
            }
            let Some(reg) = registry_weak.upgrade() else {
                return;
            };
            let Ok(node) = reg.bind::<pipewire::node::Node, _>(obj) else {
                return;
            };
            let users = sink_users.clone();
            let self_pid = self_pid.clone();
            let self_binary = self_binary.clone();
            let l = node
                .add_listener_local()
                .info(move |info| {
                    let Some(props) = info.props() else {
                        return;
                    };
                    let Some(app) = mic_app(
                        props.get("application.process.id").unwrap_or_default(),
                        props.get("application.process.binary").unwrap_or_default(),
                        props.get("node.name").unwrap_or_default(),
                        &self_pid,
                        self_binary.as_deref(),
                    ) else {
                        return;
                    };
                    let id = app.id();
                    let mut users = users.borrow_mut();
                    if !users.iter().any(|u| u.app.id() == id) {
                        users.push(MicUse {
                            app,
                            in_use: true,
                            capture_endpoints: Vec::new(),
                        });
                    }
                })
                .register();
            sink_held.borrow_mut().push(BoundNode {
                _listener: l,
                _node: node,
            });
        })
        .register();
    // One roundtrip drains the enumeration; a second flushes the bound
    // nodes' info events (measured: one is not enough).
    roundtrip(&mainloop, &core, Duration::from_secs(1))?;
    roundtrip(&mainloop, &core, Duration::from_secs(1))?;
    let users = users.borrow().clone();
    Ok(users)
}

/// Lowercase exe names of processes owning a top-level window whose title
/// has a meeting marker. X11 only; an empty list under Wayland.
fn meeting_window_exes() -> Vec<String> {
    let (conn, screen) = match x11rb::connect(None) {
        Ok(c) => c,
        Err(_) => {
            // Wayland, or no display: the browser signal is simply absent.
            return Vec::new();
        }
    };
    let conn = &conn;
    let root = conn.setup().roots[screen].root;
    let mut exes = Vec::new();
    for window in windows::clients(conn, root) {
        let title = window_title(conn, window);
        if !crate::detect::title_has_meeting_marker(&title) {
            continue;
        }
        if let Some(pid) = window_pid(conn, window) {
            if let Some(exe) = exe_name_of(pid) {
                exes.push(exe.to_lowercase());
            }
        }
    }
    exes.sort();
    exes.dedup();
    exes
}

fn window_title(conn: &x11rb::rust_connection::RustConnection, window: u32) -> String {
    // _NET_WM_NAME (UTF-8) with the Latin-1 WM_NAME as the fallback.
    for (atom, utf8) in [("_NET_WM_NAME", true), ("WM_NAME", false)] {
        let Ok(atom) = conn.intern_atom(false, atom.as_bytes()) else {
            continue;
        };
        let Ok(atom) = atom.reply() else {
            continue;
        };
        let Ok(reply) = conn
            .get_property(
                false,
                window,
                atom.atom,
                x11rb::protocol::xproto::AtomEnum::ANY,
                0,
                512,
            )
            .map_err(Into::into)
            .and_then(|c| c.reply())
        else {
            continue;
        };
        if reply.value.is_empty() {
            continue;
        }
        if utf8 {
            return String::from_utf8_lossy(&reply.value).into_owned();
        }
        return reply.value.iter().map(|&b| b as char).collect();
    }
    String::new()
}

fn window_pid(conn: &x11rb::rust_connection::RustConnection, window: u32) -> Option<u32> {
    let atom = conn.intern_atom(false, b"_NET_WM_PID").ok()?.reply().ok()?;
    conn.get_property(
        false,
        window,
        atom.atom,
        x11rb::protocol::xproto::AtomEnum::CARDINAL,
        0,
        1,
    )
    .ok()?
    .reply()
    .ok()?
    .value32()?
    .next()
}

/// Use `comm` (15 chars, no path) when the exe is unreadable.
fn exe_name_of(pid: u32) -> Option<String> {
    linked_exe_name(Path::new(&format!("/proc/{pid}/exe"))).or_else(|| {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|s| s.trim().to_owned())
    })
}

fn linked_exe_name(link: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;

    let path = std::fs::read_link(link).ok()?;
    let name = path.file_name()?.to_str()?;
    // An upgrade unlinks the old executable. Linux decorates its link, but
    // a literal filename can end the same way, even in the same directory.
    if let Some(original) = name.strip_suffix(" (deleted)") {
        let running = std::fs::metadata(link).ok()?;
        if !std::fs::metadata(&path)
            .is_ok_and(|m| (m.dev(), m.ino()) == (running.dev(), running.ino()))
        {
            return Some(original.to_owned());
        }
    }
    Some(name.to_owned())
}

pub(super) fn processes() -> io::Result<Vec<Proc>> {
    let mut procs = Vec::new();
    for entry in std::fs::read_dir("/proc")? {
        let Ok(name) = entry?.file_name().into_string() else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        // stat: "pid (comm with spaces) state ppid ..."; the parenthesised
        // comm may itself contain spaces, so parse after the last ')'.
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(after) = stat.rsplit(')').next() else {
            continue;
        };
        let mut fields = after.split_whitespace();
        let _state = fields.next();
        let Some(parent) = fields.next().and_then(|v| v.parse().ok()) else {
            continue;
        };
        let Some(exe) = exe_name_of(pid)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        procs.push(Proc { pid, parent, exe });
    }
    Ok(procs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_running_file_preserves_its_app_id_and_real_suffixes() {
        use std::fs::File;
        use std::os::fd::AsRawFd;

        // The kernel decorates open file links just as it does /proc/PID/exe.
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("firefox");
        let running = File::create(&app).unwrap();
        let literal = File::create(dir.path().join("firefox (deleted)")).unwrap();
        let replacement = dir.path().join("replacement");
        File::create(&replacement).unwrap();
        std::fs::rename(&replacement, &app).unwrap();
        let name = |file: &File| {
            linked_exe_name(Path::new(&format!("/proc/self/fd/{}", file.as_raw_fd()))).unwrap()
        };
        assert_eq!(name(&literal), "firefox (deleted)");
        let exe = name(&running);
        assert_eq!(exe, MicApp::Desktop("firefox".into()).id());
        let processes = [Proc {
            pid: 17,
            parent: 1,
            exe,
        }];
        assert_eq!(crate::detect::root_pid(&processes, "firefox"), Some(17));
    }

    #[test]
    fn the_process_list_contains_us_and_the_kernel_init() {
        let procs = processes().expect("reading /proc works on Linux");
        assert!(procs.iter().any(|p| p.pid == std::process::id()));
        assert!(procs.iter().any(|p| p.pid == 1));
        assert!(
            procs.iter().all(|p| !p.exe.is_empty()),
            "every listed process has an exe name"
        );
    }

    #[test]
    fn capture_nodes_exclude_hark_by_pid_or_binary() {
        let app = |pid, binary, name| mic_app(pid, binary, name, "17", Some("hark"));
        assert_eq!(app("17", "other", "zoom"), None);
        assert_eq!(app("42", "/opt/bin/hark", "zoom"), None);
        assert_eq!(app("", "hark", ""), None);
        assert_eq!(app("42", "", ""), None);
        assert_eq!(app("42", "", "zoom"), Some(MicApp::Desktop("zoom".into())));
        assert_eq!(
            app("42", "firefox", "zoom"),
            Some(MicApp::Desktop("firefox".into()))
        );
    }
}
