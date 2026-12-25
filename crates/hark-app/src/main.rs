//! Hark: push-to-talk dictation for the desktop.
//!
//! The main thread owns the eframe event loop (and, from CP5, the tray);
//! the dictation pipeline runs on worker threads behind a channel. Debug
//! builds keep a console for logs; release builds are windowless (any
//! future console child process must set CREATE_NO_WINDOW).
//!
//! Logging hygiene, unchanged from hark-cli: lengths, counts, millis, and
//! config labels only. Key material, raw audio, and transcript text are
//! structurally absent from every log call site.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
#[cfg(target_os = "macos")]
mod macos;
mod meeting;
mod meeting_prompt;
mod model_download;
mod overlay;
mod pipeline;
mod storage;
mod theme;
mod tray;
mod ui;
mod update;
mod window_behavior;
mod window_state;

use std::time::{Duration, Instant};

/// When the updater relaunches us it spawns the new process before the outgoing
/// one has released its single-instance lock, so the lock is briefly still held
/// at startup. Poll for it up to this long before giving up, rather than losing
/// the race and exiting — which left the user with no running Hark after
/// "Download & install".
const RELAUNCH_LOCK_WAIT: Duration = Duration::from_secs(5);
const RELAUNCH_LOCK_POLL: Duration = Duration::from_millis(100);
const UPDATE_FAILED_FLAG: &str = "--update-start-failed";

/// Rotate the log at startup if it exceeds this size, keeping one backup.
const LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;

fn main() -> eframe::Result {
    // Packaging can validate the linked executable without acquiring the real
    // singleton, opening the microphone/keychain, or prompting for permission.
    if std::env::args().any(|arg| arg == "--version") {
        println!("Hark {}", update::CURRENT_VERSION);
        return Ok(());
    }
    let launched_hidden = std::env::args().any(|a| a == hark_autostart::HIDDEN_FLAG);
    let relaunched = std::env::args().any(|a| a == hark_update::RELAUNCHED_FLAG);
    // A second launch must not rotate a log the first process still owns.
    // A failed guard check is fail-open for the UI but stderr-only for logs.
    let instance = acquire_instance(relaunched);
    init_logging(matches!(instance, Ok(Some(_))));
    install_panic_hook();
    // The version first, and on its own line: a log that does not say which
    // build wrote it cannot answer "is this the fix, or the bug it replaced?",
    // which is the first question every report about a shipped build raises.
    log::info!("Hark {}", env!("CARGO_PKG_VERSION"));
    log::info!("startup: launched_hidden={launched_hidden} relaunched={relaunched}");

    // Bound to a named variable, not `_`: dropping the guard releases the lock,
    // and `let _ =` would do that on this very line. It must live to the end of
    // main, past run_native.
    let _instance_guard = match instance {
        Ok(Some(guard)) => Some(guard),
        Ok(None) => {
            // Autostart plus a manual launch is the common way here. Before
            // exiting, ask the running instance to show itself: a user who
            // clicked the Start menu entry or the shortcut is asking to *see*
            // Hark, and an app that answers a launch with nothing at all reads
            // as broken. The two exceptions are launches that never wanted a
            // window in the first place: the updater's relaunch (a silent
            // handover) and the autostart entry's `--hidden`.
            let activate = !relaunched && !launched_hidden;
            log::info!("startup: another Hark instance is already running (activate={activate})");
            if activate {
                if let Err(e) = hark_single_instance::signal_existing() {
                    log::warn!("startup: could not activate the running instance ({e})");
                }
            }
            return Ok(());
        }
        // Fail open: a guard that can block startup is worse than the double
        // instance it exists to prevent.
        Err(e) => {
            log::warn!("startup: single-instance check failed ({e}); starting anyway");
            None
        }
    };

    #[cfg(windows)]
    if _instance_guard.is_some() {
        if let Err(e) = std::thread::Builder::new()
            .name("hark-update-cleanup".into())
            .spawn(|| {
                if let Err(e) = hark_update::clean_installer() {
                    log::warn!("could not clean up the staged installer: {e}");
                }
            })
        {
            log::warn!("could not start update cleanup: {e}");
        }
    }

    // Install Hark's TLS provider before any network client is constructed.
    hark_crypto::tls::install_default_provider();
    let update_failed = std::env::args().any(|a| a == UPDATE_FAILED_FLAG);
    let (tx, rx) = std::sync::mpsc::channel();
    let result = eframe::run_native(
        "Hark",
        native_options(),
        Box::new(move |cc| Ok(Box::new(app::HarkApp::new(cc, tx, update_failed)))),
    );
    // Release the injection handle after egui drops its clipboard, even if
    // the event loop failed. The last X11 handle performs manager handoff.
    #[cfg(target_os = "linux")]
    hark_pipeline::release_x11_clipboard();
    result?;
    // run_and_return saves the root geometry and drops the app, closing
    // capture and both event pumps, before Setup can ask Windows to quit.
    if let Ok(handoff) = rx.try_recv() {
        if let Err(error) = handoff.launch() {
            log::error!("update handoff failed: {error}");
            // Tray event pumps are process-global. Start fresh instead of
            // attaching two sets of receivers to the same event stream.
            if let Err(error) = reopen_after_failed_update() {
                log::error!("could not reopen Hark after the failed update: {error}");
            }
        }
    }
    Ok(())
}

fn reopen_after_failed_update() -> std::io::Result<()> {
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command.args([hark_update::RELAUNCHED_FLAG, UPDATE_FAILED_FLAG]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command.spawn()?;
    Ok(())
}

fn native_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Hark")
            // First-launch geometry only: a remembered size and position are
            // applied on the first frame instead (`window_state`).
            .with_inner_size(window_state::DEFAULT_SIZE)
            .with_min_inner_size(window_state::MIN_SIZE)
            // Launch hidden: when a key resolves the app lives in the tray
            // (CP5); `HarkApp::new` shows the window only when it needs
            // attention (onboarding, config error, stopped pipeline).
            .with_visible(false)
            // Request a transparent wgpu surface so the overlay's clear
            // preserves alpha. The main window's panels fully paint it
            // (see `HarkApp::clear_color`).
            .with_transparent(true),
        // eframe's auto-save can store the recording pill's geometry as
        // the main window's. `window_state` remembers only the root window's
        // geometry, while eframe still persists egui memory.
        persist_window: false,
        run_and_return: true,
        ..Default::default()
    }
}

/// Send logs somewhere a user can actually find them.
///
/// A release build is `windows_subsystem = "windows"`: it has no console, so
/// env_logger's stderr goes nowhere and every log line the app writes is lost —
/// which is exactly what turns a "sometimes it gets stuck" report into a
/// guessing game. Release builds therefore log to a file next to the history
/// database; debug builds keep the console. The log is safe to share by
/// construction: this codebase logs lengths, counts, millis, and config labels
/// only — never key material, audio, or transcript text.
fn init_logging(owns_instance: bool) {
    let mut builder =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    // Debug keeps stderr so `cargo run` still prints; release has no console.
    let path = (!cfg!(debug_assertions)).then(log_path).flatten();
    if let Some(file) = path
        .as_deref()
        .and_then(|path| open_log_file(path, owns_instance))
    {
        builder.target(env_logger::Target::Pipe(Box::new(file)));
    }
    builder.init();
    if let Some(path) = path.filter(|_| owns_instance) {
        log::info!("log file: {}", path.display());
    }
}

/// Write panics to the log file instead of dropping them on the floor.
///
/// A windowless Windows release has no stderr for the default hook (see
/// [`init_logging`]). A panic unwinding out of `main` is an ordinary exit
/// with code 101, so Windows Error Reporting records nothing. Destructors
/// still run and can make the log look like a clean shutdown.
///
/// The payload is a panic message — lengths, indices and type names — so it
/// carries no key material, audio, or transcript text, and logging it keeps
/// this module's hygiene rule.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("<unnamed>").to_string();
        let location = match info.location() {
            Some(l) => format!("{}:{}:{}", l.file(), l.line(), l.column()),
            None => "an unknown location".to_string(),
        };
        log::error!(
            "PANIC on thread '{name}' at {location}: {}",
            info.payload_as_str().unwrap_or("<non-string payload>")
        );
        previous(info);
    }));
}

fn log_path() -> Option<std::path::PathBuf> {
    hark_config::default_data_dir().map(|dir| dir.join("hark.log"))
}

/// Open the log for appending, rotating first if the old one has grown past
/// [`LOG_MAX_BYTES`]. Every failure here returns `None` and leaves logging on
/// stderr: not being able to write a log must never stop the app starting.
fn open_log_file(path: &std::path::Path, owns_instance: bool) -> Option<std::fs::File> {
    if !owns_instance {
        return None;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_MAX_BYTES) {
        // One backup, replaced each rotation. A failed rename just means this
        // run keeps appending to a slightly oversized log.
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

/// Claim the single-instance lock. `Ok(None)` means another Hark holds it.
/// Normal launches try once. An updater relaunch polls for up to
/// [`RELAUNCH_LOCK_WAIT`] while the outgoing instance releases the lock.
fn acquire_instance(
    relaunched: bool,
) -> Result<Option<hark_single_instance::InstanceGuard>, hark_single_instance::Error> {
    let guard = hark_single_instance::acquire()?;
    if guard.is_some() || !relaunched {
        return Ok(guard);
    }
    let deadline = Instant::now() + RELAUNCH_LOCK_WAIT;
    while Instant::now() < deadline {
        std::thread::sleep(RELAUNCH_LOCK_POLL);
        if let Some(guard) = hark_single_instance::acquire()? {
            return Ok(Some(guard));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_instance_owner_can_append_or_rotate_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hark.log");
        let backup = path.with_extension("log.1");
        let mut active = open_log_file(&path, true).unwrap();
        std::io::Write::write_all(&mut active, &vec![0; LOG_MAX_BYTES as usize + 1]).unwrap();
        assert!(open_log_file(&path, false).is_none());
        assert!(!backup.exists());
        assert_eq!(path.metadata().unwrap().len(), LOG_MAX_BYTES + 1);
        drop(active);
        let next = open_log_file(&path, true).unwrap();
        assert_eq!(next.metadata().unwrap().len(), 0);
        assert_eq!(backup.metadata().unwrap().len(), LOG_MAX_BYTES + 1);
    }
}
