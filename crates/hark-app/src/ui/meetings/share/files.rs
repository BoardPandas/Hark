//! Native dialogs and filesystem actions for meeting workers.

use std::path::{Path, PathBuf};

pub(super) fn meeting_dir(id: &str) -> Option<PathBuf> {
    hark_config::default_data_dir().map(|d| d.join("meetings").join(id))
}

/// Ask where to save. `None` when cancelled (or no dialog helper on this
/// machine). Runs on a worker thread, owned by Hark's window (plan §4.10) so
/// it stays in front of it rather than surfacing behind it.
///
/// Linux tries `zenity`, then `kdialog` if zenity is absent. This supports
/// desktops with only kdialog and no working portal. Missing both helpers
/// counts as cancellation.
pub(in crate::ui) fn ask_path(file_name: &str, filter: &str, ext: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let dialog = rfd::FileDialog::new()
            .set_file_name(file_name)
            .add_filter(filter, &[ext]);
        let dialog = match parent::MainWindow::find() {
            Some(window) => dialog.set_parent(&window),
            None => dialog,
        };
        dialog.save_file()
    }
    #[cfg(target_os = "macos")]
    {
        let _ = filter;
        crate::macos::save_file(file_name, ext)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        use std::os::unix::ffi::OsStringExt;
        for (program, arguments) in save_helpers(std::env::home_dir(), file_name, filter, ext) {
            let Ok(which) = which(program) else {
                continue;
            };
            let output = std::process::Command::new(which).args(arguments).output();
            match output {
                Ok(mut output) if output.status.success() => {
                    if output.stdout.last() == Some(&b'\n') {
                        output.stdout.pop();
                    }
                    return (!output.stdout.is_empty())
                        .then(|| PathBuf::from(std::ffi::OsString::from_vec(output.stdout)));
                }
                _ => return None, // cancelled, or the helper itself failed
            }
        }
        None
    }
}

/// A user export belongs in a durable folder. Without an absolute home,
/// leave the initial directory to the helper and keep the name option-safe.
#[cfg(not(any(windows, target_os = "macos")))]
fn save_helpers(
    home: Option<PathBuf>,
    file_name: &str,
    filter: &str,
    ext: &str,
) -> [(&'static str, Vec<std::ffi::OsString>); 2] {
    let suggested = home
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| PathBuf::from("."))
        .join(file_name);
    let mut filename = std::ffi::OsString::from("--filename=");
    filename.push(&suggested);
    [
        (
            "zenity",
            vec![
                "--file-selection".into(),
                "--save".into(),
                "--confirm-overwrite".into(),
                filename,
                format!("--file-filter={filter}|*.{ext}").into(),
            ],
        ),
        (
            "kdialog",
            vec![
                "--getsavefilename".into(),
                suggested.into_os_string(),
                format!("{filter} (*.{ext})").into(),
            ],
        ),
    ]
}

/// The first of these programs that exists on `PATH`.
#[cfg(not(any(windows, target_os = "macos")))]
fn which(program: &str) -> Result<PathBuf, std::io::Error> {
    let path = std::env::var_os("PATH").ok_or_else(|| std::io::Error::other("no PATH"))?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(program);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(std::io::Error::other(format!("{program} is not installed")))
}

pub(super) fn save_text(name: String, body: String, filter: &str, ext: &str) -> String {
    let Some(path) = ask_path(&name, filter, ext) else {
        return "Save cancelled.".to_string();
    };
    match write_file(&path, body.as_bytes()) {
        Ok(()) => format!("Saved to {}.", path.display()),
        Err(e) => format!("Could not save: {e}"),
    }
}

pub(super) fn save_audio(
    dir: Option<PathBuf>,
    name: String,
    mp3: bool,
    audio_key: Option<&hark_crypto::AudioKey>,
) -> String {
    let Some(source) = dir
        .as_deref()
        .and_then(|dir| hark_audio::mp3::meeting_audio_with_key(dir, audio_key))
    else {
        return "This meeting's audio is no longer on this device.".to_string();
    };
    let (filter, ext) = if mp3 {
        ("MP3 audio", "mp3")
    } else {
        ("WAV audio", "wav")
    };
    let Some(path) = ask_path(&name, filter, ext) else {
        return "Save cancelled.".to_string();
    };
    if let Err(error) = check_export_path(&path) {
        return format!("Could not save the audio: {error}");
    }
    let result = if mp3 {
        hark_audio::export_mono_mp3_with_key(&source, &path, audio_key)
    } else {
        hark_audio::export_mono_wav_with_key(&source, &path, audio_key)
    };
    match result {
        Ok(()) => format!("Saved to {}.", path.display()),
        Err(e) => format!("Could not save the audio: {e}"),
    }
}

/// Sharing must never replace Hark's source audio or lifecycle markers.
/// Resolve both parents so a junction/symlink cannot bypass the boundary.
pub(super) fn check_export_path(path: &Path) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("Choose an export folder."))?
        .canonicalize()?;
    if let Some(root) = hark_config::default_data_dir().map(|dir| dir.join("meetings")) {
        if let Ok(root) = root.canonicalize() {
            if parent.starts_with(root) {
                return Err(std::io::Error::other(
                    "Choose a folder outside Hark's meeting storage.",
                ));
            }
        }
    }
    Ok(())
}

/// Encode fully before this boundary; failed writes leave an existing export
/// untouched. The unique temporary file is ours alone, never a user's .tmp.
pub(super) fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_with(path, bytes, &mut std::fs::OpenOptions::new())
}

/// As [`write_file`], readable only by this user where the OS has file modes.
/// On Windows the file takes its folder's permissions.
pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    write_with(path, bytes, &mut options)
}

fn write_with(
    path: &Path,
    bytes: &[u8],
    options: &mut std::fs::OpenOptions,
) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    check_export_path(path)?;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(
        ".hark-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = path.with_file_name(name);
    let mut file = options.write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Settings opens the root directory without selecting any meeting's audio.
pub(in crate::ui) fn open_meetings_folder() {
    let spawned = std::thread::Builder::new()
        .name("hark-open-meetings".to_owned())
        .spawn(|| {
            let Some(dir) = hark_config::default_data_dir().map(|d| d.join("meetings")) else {
                return;
            };
            if let Err(e) = std::fs::create_dir_all(&dir) {
                log::warn!("cannot create the meetings folder: {e}");
                return;
            }
            if let Err(error) = open_folder(&dir, None) {
                log::warn!("{error}");
            }
        });
    if let Err(error) = spawned {
        log::warn!("cannot start the meetings folder worker: {error}");
    }
}

/// Reveal the meeting's audio when a recording is still available.
pub(super) fn show_in_folder(dir: Option<PathBuf>) -> String {
    let Some(dir) = dir else {
        return "No data folder on this device.".to_string();
    };
    let target = [
        hark_audio::ARCHIVE_FILE,
        hark_audio::spool::ME_FILE,
        hark_audio::spool::THEM_FILE,
    ]
    .iter()
    .map(|f| dir.join(f))
    .find(|p| p.exists());
    match open_folder(&dir, target.as_deref()) {
        Ok(message) => message.to_owned(),
        Err(message) => message,
    }
}

fn open_folder(dir: &Path, target: Option<&Path>) -> Result<&'static str, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer is a GUI program, but the rule for a windowless app is
        // absolute: every child process gets CREATE_NO_WINDOW (LL-G).
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = std::process::Command::new("explorer.exe");
        match target {
            Some(file) => cmd.arg(format!("/select,{}", file.display())),
            None => cmd.arg(dir),
        };
        cmd.creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| "Opened the meeting's folder.")
            .map_err(|e| format!("Could not open the folder: {e}"))
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = std::process::Command::new("/usr/bin/open");
        if let Some(file) = target {
            command.arg("-R").arg(file);
        } else {
            command.arg(dir);
        }
        match command.status() {
            Ok(status) if status.success() => Ok("Opened the meeting’s folder."),
            Ok(status) => Err(format!("Could not open Finder ({status}).")),
            Err(error) => Err(format!("Could not open Finder: {error}")),
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        // Ask the file manager to show the file, the xdg way; opening the
        // folder is the fallback when no manager owns the interface.
        if let Some(url) = target.and_then(file_uri) {
            let shown = std::process::Command::new("dbus-send")
                .args([
                    "--session",
                    "--print-reply",
                    "--dest=org.freedesktop.FileManager1",
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1.ShowItems",
                ])
                .arg(format!("array:string:{url}"))
                .arg("string:")
                .stdout(std::process::Stdio::null())
                .status();
            if shown.is_ok_and(|s| s.success()) {
                return Ok("Opened the meeting's folder.");
            }
        }
        match std::process::Command::new("xdg-open")
            .arg(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            Ok(status) if status.success() => Ok("Opened the meeting's folder."),
            _ => Err(format!("The audio is in {}.", dir.display())),
        }
    }
}

/// Keep only separators and unreserved bytes. In particular, dbus-send
/// would split a literal comma into a second item in its string array.
#[cfg(not(any(windows, target_os = "macos")))]
fn file_uri(path: &Path) -> Option<String> {
    use std::fmt::Write;
    if !path.is_absolute() {
        return None;
    }
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            write!(uri, "%{byte:02X}").expect("writing to a string");
        }
    }
    Some(uri)
}

/// Only the main window has this title within our process. Other processes
/// may have an identically titled window ahead of it in the Z order.
#[cfg(windows)]
pub(super) fn main_window() -> Option<windows::Win32::Foundation::HWND> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId};
    owned_window(|previous| {
        // SAFETY: only enumerate top-level handles and read their owner PIDs.
        let hwnd = unsafe { FindWindowExW(None, previous, PCWSTR::null(), w!("Hark")) }.ok()?;
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        Some((hwnd, pid))
    })
}

#[cfg(any(windows, test))]
fn owned_window<T: Copy>(mut next: impl FnMut(Option<T>) -> Option<(T, u32)>) -> Option<T> {
    let mut previous = None;
    while let Some((window, pid)) = next(previous) {
        if pid == std::process::id() {
            return Some(window);
        }
        previous = Some(window);
    }
    None
}

/// Look up the dialog parent on the worker thread so no handle crosses threads.
#[cfg(windows)]
mod parent {
    use raw_window_handle::{
        DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
        RawWindowHandle, Win32WindowHandle, WindowHandle, WindowsDisplayHandle,
    };
    use std::num::NonZeroIsize;

    pub struct MainWindow(NonZeroIsize);

    impl MainWindow {
        pub fn find() -> Option<MainWindow> {
            let hwnd = super::main_window()?;
            NonZeroIsize::new(hwnd.0 as isize).map(MainWindow)
        }
    }

    impl HasWindowHandle for MainWindow {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = RawWindowHandle::Win32(Win32WindowHandle::new(self.0));
            // SAFETY: the handle is a live top-level window for as long as the
            // dialog runs (Hark's main window outlives any dialog it opens).
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    impl HasDisplayHandle for MainWindow {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            let raw = RawDisplayHandle::Windows(WindowsDisplayHandle::new());
            // SAFETY: Windows has no display connection to outlive.
            Ok(unsafe { DisplayHandle::borrow_raw(raw) })
        }
    }
}

#[cfg(test)]
mod tests;
