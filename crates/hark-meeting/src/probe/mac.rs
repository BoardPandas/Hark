//! macOS detection facts come from Core Audio process objects (14.2+).
//! A running application alone never counts as microphone use. Browser
//! titles are inspected only in memory and absent titles fail closed.
#[cfg(target_os = "macos")]
use crate::detect::Proc;
use crate::detect::{title_has_meeting_marker, MicApp, MicUse, Snapshot, BROWSERS};
#[cfg(target_os = "macos")]
use hark_audio::core_audio_mac::{audio_processes, visit_window_titles};
#[cfg(target_os = "macos")]
use std::io;

#[cfg(target_os = "macos")]
pub fn snapshot() -> io::Result<Snapshot> {
    let processes = audio_processes()?
        .into_iter()
        .map(|p| (p.app_id, p.input_running));
    Ok(detection_snapshot(processes, |visit| {
        visit_window_titles(visit)
    }))
}

fn detection_snapshot(
    processes: impl IntoIterator<Item = (String, bool)>,
    scan: impl FnOnce(&mut dyn FnMut(&str, &str)),
) -> Snapshot {
    let users: Vec<_> = processes
        .into_iter()
        .filter(|(_, input_running)| *input_running)
        .map(|(id, _)| MicUse {
            // A macOS bundle identifier has the same stable matching semantics as
            // a Windows package family; Hark's PID was excluded by the native probe.
            app: MicApp::Packaged(id),
            in_use: true,
            capture_endpoints: Vec::new(),
        })
        .collect();
    let browsers: Vec<_> = users
        .iter()
        .filter_map(|user| match &user.app {
            MicApp::Packaged(id) if BROWSERS.contains(&id.as_str()) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let mut meeting_windows = Vec::new();
    if !browsers.is_empty() {
        scan(&mut |id, title| {
            if browsers.contains(&id)
                && title_has_meeting_marker(title)
                && !meeting_windows.iter().any(|existing| existing == id)
            {
                meeting_windows.push(id.to_owned());
            }
        });
    }
    Snapshot {
        users,
        meeting_windows,
    }
}

#[cfg(target_os = "macos")]
pub fn processes() -> io::Result<Vec<Proc>> {
    Ok(audio_processes()?
        .into_iter()
        .map(|p| Proc {
            pid: p.pid,
            parent: p.parent,
            exe: p.app_id,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME: &str = "com.google.chrome";
    const SAFARI: &str = "com.apple.safari";

    #[test]
    fn no_title_scan_for_idle_browsers_and_non_browser_calls() {
        let processes = [(CHROME.into(), false), ("us.zoom.xos".into(), true)];
        let snapshot = detection_snapshot(processes, |_| panic!("unexpected window scan"));
        assert_eq!(snapshot.users.len(), 1);
        assert!(snapshot.meeting_windows.is_empty());
    }

    #[test]
    fn only_active_browsers_with_a_matching_title_count() {
        let processes = [(CHROME.into(), true), (SAFARI.into(), false)];
        let snapshot = detection_snapshot(processes, |visit| {
            visit(SAFARI, "Meet - other");
            visit(CHROME, "Inbox");
            visit(CHROME, "Meet - call");
            visit(CHROME, "Meet - call");
        });
        assert_eq!(snapshot.meeting_windows, [CHROME]);
        let no_titles = detection_snapshot([(CHROME.into(), true)], |_| {});
        assert!(no_titles.meeting_windows.is_empty());
    }
}
