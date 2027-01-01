//! Optional, one-shot foreground app identity. No window titles are queried.
//! A single bounded worker isolates OS lookups from audio, hotkeys and STT.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

struct Request {
    started: Instant,
    reply: mpsc::Sender<Option<String>>,
}

// One process-wide worker, including across settings/pipeline restarts. If a
// display server stops answering, it cannot accumulate threads or requests.
static PROBE: OnceLock<Option<SyncSender<Request>>> = OnceLock::new();
const MAX_SNAPSHOT_AGE: Duration = Duration::from_millis(150);

/// The app one dictation is aimed at, looked up at engagement. It is polled
/// and never waited for: an answer that is not there yet means "unknown app",
/// so a slow OS can cost a dictation its app's voice but never any time.
#[derive(Default)]
pub(crate) struct AppLookup {
    pending: Option<Receiver<Option<String>>>,
    app: Option<String>,
}

impl AppLookup {
    /// Off means no OS query and no helper thread.
    pub(crate) fn start(enabled: bool) -> Self {
        AppLookup {
            pending: request(enabled),
            app: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn found(app: &str) -> Self {
        AppLookup {
            pending: None,
            app: Some(app.to_string()),
        }
    }

    pub(crate) fn app(&mut self) -> Option<&str> {
        if let Some(answer) = self.pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.app = answer;
            self.pending = None;
        }
        self.app.as_deref()
    }
}

/// The app in front right now, waiting the moment the answer takes. For a step
/// that is already seconds long; a dictation uses [`AppLookup`] and never
/// waits.
pub(crate) fn current_app() -> Option<String> {
    request(true)?.recv_timeout(MAX_SNAPSHOT_AGE).ok().flatten()
}

/// Whether this session can say which app is in front. Wayland does not.
pub fn can_see_apps() -> bool {
    #[cfg(target_os = "linux")]
    {
        local_x11()
    }
    #[cfg(not(target_os = "linux"))]
    {
        cfg!(any(windows, target_os = "macos"))
    }
}

/// How often [`next_app`] looks, and for how many looks in a row an app must
/// stay in front. A second skips the task switcher and the taskbar, which are
/// in front for a moment on the way to the app the user means.
const PICK_INTERVAL: Duration = Duration::from_millis(200);
const PICK_SAMPLES: u32 = 5;

/// Wait for the user to switch to another app and return its name, as the
/// voice rules know it. `None` when cancelled or when `timeout` passes.
/// Blocks: call it from a helper thread, while Hark's window is in front.
pub fn next_app(timeout: Duration, cancelled: &AtomicBool) -> Option<String> {
    let looks = (timeout.as_millis() / PICK_INTERVAL.as_millis()) as u32;
    settle(looks, || {
        std::thread::sleep(PICK_INTERVAL);
        (!cancelled.load(Ordering::Relaxed)).then(|| platform_app().and_then(valid_label))
    })
}

/// The first app other than the one seen first to stay for [`PICK_SAMPLES`]
/// looks. `look` returns `None` to give up.
fn settle(looks: u32, mut look: impl FnMut() -> Option<Option<String>>) -> Option<String> {
    let own = look()??;
    let (mut candidate, mut seen) = (None, 0);
    for _ in 0..looks {
        let app = look()?.filter(|app| *app != own);
        seen = if app == candidate { seen + 1 } else { 1 };
        candidate = app;
        if candidate.is_some() && seen >= PICK_SAMPLES {
            return candidate;
        }
    }
    None
}

fn request(enabled: bool) -> Option<Receiver<Option<String>>> {
    if !enabled {
        return None;
    }
    let probe = PROBE.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(1);
        match std::thread::Builder::new()
            .name("hark-app-insights".into())
            .spawn(move || run(rx, platform_app))
        {
            Ok(_) => Some(tx),
            Err(_) => {
                log::warn!("foreground app insights worker unavailable");
                None
            }
        }
    });
    let (reply, rx) = mpsc::channel();
    probe
        .as_ref()?
        .try_send(Request {
            started: Instant::now(),
            reply,
        })
        .ok()?;
    Some(rx)
}

fn run(rx: Receiver<Request>, mut lookup: impl FnMut() -> Option<String>) {
    while let Ok(request) = rx.recv() {
        // A queued request must never look at whichever app gained focus long
        // after the dictation started. Slow/late metadata is simply unknown.
        let label = if request.started.elapsed() <= MAX_SNAPSHOT_AGE {
            let label = lookup().and_then(valid_label);
            (request.started.elapsed() <= MAX_SNAPSHOT_AGE)
                .then_some(label)
                .flatten()
        } else {
            None
        };
        let _ = request.reply.send(label);
    }
}

fn valid_label(label: String) -> Option<String> {
    let label = label.trim();
    if label.is_empty()
        || label.chars().count() > 128
        || label
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
    {
        return None;
    }
    Some(label.to_string())
}

#[cfg(target_os = "linux")]
fn local_x11_session(display: &str, session_type: Option<&str>, has_wayland_display: bool) -> bool {
    !has_wayland_display
        && !session_type.is_some_and(|value| value.eq_ignore_ascii_case("wayland"))
        && (display.starts_with(':') || display.starts_with("unix:"))
}

/// XWayland exposes only X11 clients, which would mislabel native clients.
/// Do not infer focus from the last X11 window in a Wayland session.
/// A remote/SSH-forwarded X server's PID belongs to a different machine.
/// Never interpret it as an unrelated process in this machine's /proc.
#[cfg(target_os = "linux")]
fn local_x11() -> bool {
    std::env::var("DISPLAY").is_ok_and(|display| {
        local_x11_session(
            &display,
            std::env::var("XDG_SESSION_TYPE").ok().as_deref(),
            std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()),
        )
    })
}

#[cfg(target_os = "linux")]
fn platform_app() -> Option<String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

    if !local_x11() {
        return None;
    }
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    let active = conn
        .intern_atom(true, b"_NET_ACTIVE_WINDOW")
        .ok()?
        .reply()
        .ok()?
        .atom;
    let window = conn
        .get_property(false, root, active, AtomEnum::WINDOW, 0, 1)
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .next()?;
    if window == 0 {
        return None;
    }
    let pid_atom = conn
        .intern_atom(true, b"_NET_WM_PID")
        .ok()?
        .reply()
        .ok()?
        .atom;
    let pid = conn
        .get_property(false, window, pid_atom, AtomEnum::CARDINAL, 0, 1)
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .next()?;
    let executable = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    Some(executable.file_name()?.to_str()?.to_string())
}

/// A shared frame is never a useful app identity. If no single hosted app
/// can be identified, leave the sample unknown like any other failed lookup.
#[cfg(any(windows, test))]
fn windows_app_label(owner: String, hosted_app: impl FnOnce() -> Option<String>) -> Option<String> {
    const FRAME_HOST: &str = "ApplicationFrameHost";
    if owner.eq_ignore_ascii_case(FRAME_HOST) {
        hosted_app().filter(|name| !name.eq_ignore_ascii_case(FRAME_HOST))
    } else {
        Some(owner)
    }
}

#[cfg(windows)]
fn window_owner(window: windows::Win32::Foundation::HWND) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    struct Process(HANDLE);
    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: owns the successful OpenProcess handle exactly once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    // SAFETY: query-only APIs, with caller-owned output buffers. No message
    // is sent to the target app, and no window text is read.
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(window, Some(&mut pid)) == 0 {
            return None;
        }
        let process = Process(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buffer = [0_u16; 32_768];
        let mut length = buffer.len() as u32;
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
        .ok()?;
        let path = String::from_utf16(&buffer[..length as usize]).ok()?;
        let name = std::path::Path::new(&path).file_stem()?.to_str()?;
        Some(name.to_string())
    }
}

#[cfg(windows)]
fn platform_app() -> Option<String> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetForegroundWindow, IsWindowVisible,
    };

    // SAFETY: these are borrowed HWNDs. Search only the foreground frame's
    // direct children by class, with a null title filter. If focus moves or
    // multiple CoreWindows are present there is no unambiguous sample.
    unsafe {
        let frame = GetForegroundWindow();
        if frame.is_invalid() {
            return None;
        }
        windows_app_label(window_owner(frame)?, || {
            let class = w!("Windows.UI.Core.CoreWindow");
            let child = FindWindowExW(Some(frame), None, class, PCWSTR::null()).ok()?;
            if !IsWindowVisible(child).as_bool()
                || FindWindowExW(Some(frame), Some(child), class, PCWSTR::null()).is_ok()
                || GetForegroundWindow() != frame
            {
                return None;
            }
            window_owner(child)
        })
    }
}

#[cfg(target_os = "macos")]
fn platform_app() -> Option<String> {
    // NSRunningApplication properties are thread-safe. This reads app
    // identity only; it neither creates UI nor requests Accessibility access.
    objc2::rc::autoreleasepool(|_| {
        let app = objc2_app_kit::NSWorkspace::sharedWorkspace().frontmostApplication()?;
        Some(app.localizedName()?.to_string())
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn platform_app() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lookup_is_polled_once_answered_and_never_waited_for() {
        let (tx, rx) = mpsc::channel();
        let mut lookup = AppLookup {
            pending: Some(rx),
            app: None,
        };
        assert_eq!(lookup.app(), None, "still looking");
        tx.send(Some("slack".to_string())).unwrap();
        assert_eq!(lookup.app(), Some("slack"));
        assert_eq!(lookup.app(), Some("slack"), "the answer is kept");
        assert_eq!(AppLookup::default().app(), None);
    }

    #[test]
    fn picking_an_app_skips_hark_and_anything_passing_through() {
        let pick = |seen: &[Option<&str>]| {
            let mut seen = seen.iter().map(|app| app.map(str::to_string));
            settle(20, || seen.next())
        };
        let hark = [Some("hark-app"); 3];
        let switcher = [Some("explorer"); 4];
        let slack = [Some("slack"); 5];
        let way: Vec<_> = [&hark[..], &switcher, &[None], &slack].concat();
        assert_eq!(pick(&way).as_deref(), Some("slack"));
        // Left before it settled, or never left Hark: nothing is picked.
        assert_eq!(pick(&[&hark[..], &slack[..4]].concat()), None);
        assert_eq!(pick(&[Some("hark-app"); 30]), None);
        // Without knowing which app is Hark, any pick could be Hark itself.
        assert_eq!(pick(&[&[None], &slack[..]].concat()), None);
    }

    #[test]
    fn disabled_capture_does_not_request_metadata() {
        assert!(request(false).is_none());
    }

    #[test]
    fn windows_shared_frame_is_never_credited_as_the_application() {
        let host = "ApplicationFrameHost";
        for app in ["Calculator", "SystemSettings"] {
            assert_eq!(
                windows_app_label(host.into(), || Some(app.into())).as_deref(),
                Some(app)
            );
        }
        assert_eq!(windows_app_label(host.to_lowercase(), || None), None);
        assert_eq!(windows_app_label(host.into(), || Some(host.into())), None);
        assert_eq!(
            windows_app_label("editor".into(), || panic!(
                "ordinary app inspected children"
            ))
            .as_deref(),
            Some("editor")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wayland_and_remote_displays_never_masquerade_as_local_x11_apps() {
        assert!(local_x11_session(":0", Some("x11"), false));
        assert!(local_x11_session("unix:1", None, false));
        assert!(!local_x11_session(":0", Some("wayland"), false));
        assert!(!local_x11_session(":0", Some("x11"), true));
        assert!(!local_x11_session("localhost:10.0", Some("x11"), false));
        assert!(!local_x11_session("remote:0", None, false));
    }

    #[test]
    fn stale_request_never_queries_current_focus() {
        let (tx, rx) = mpsc::sync_channel(1);
        let (reply, result) = mpsc::channel();
        tx.send(Request {
            started: Instant::now() - MAX_SNAPSHOT_AGE - Duration::from_secs(1),
            reply,
        })
        .unwrap();
        drop(tx);
        run(rx, || {
            panic!("expired request must not inspect current focus")
        });
        assert_eq!(result.recv().unwrap(), None);
    }

    #[test]
    fn labels_cannot_persist_paths_control_characters_or_unbounded_strings() {
        assert_eq!(
            valid_label(" Visual Studio Code ".into()).as_deref(),
            Some("Visual Studio Code")
        );
        for label in [
            "",
            "\n",
            "/usr/bin/editor",
            "C:\\Users\\name\\editor.exe",
            "editor\nprivate",
            &"a".repeat(129),
        ] {
            assert_eq!(valid_label(label.into()), None);
        }
    }
}
