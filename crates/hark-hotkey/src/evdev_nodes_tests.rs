//! No input hardware here: regular files stand in for event nodes where the
//! listing matters, hand-made listings where the inode must be controlled, and
//! a scripted opener records every open.

use super::*;
use crate::hook_linux::is_own_device;
use std::os::unix::fs::PermissionsExt;

/// What the fake opener finds at each path, and the paths it was asked for.
#[derive(Default)]
struct Bench {
    nodes: Nodes,
    devices: Vec<(PathBuf, u32)>,
    /// `(device name, chord-capable)`; an absent path fails to open.
    hardware: HashMap<PathBuf, (&'static str, bool)>,
    opened: Vec<PathBuf>,
}

impl Bench {
    /// One pass. Returns the paths opened during it, sorted.
    fn pass(&mut self, listing: Vec<(PathBuf, Stamp)>, now: Instant) -> Vec<PathBuf> {
        let start = self.opened.len();
        let (hardware, opened) = (&self.hardware, &mut self.opened);
        self.nodes.update(listing, &mut self.devices, now, |path| {
            opened.push(path.to_path_buf());
            match hardware.get(path) {
                None => Err(io::ErrorKind::PermissionDenied.into()),
                Some((name, keys)) if is_own_device(Some(name)) || !keys => Ok(None),
                // The handle is the open's ordinal, so a reopen shows.
                Some(_) => Ok(Some(opened.len() as u32)),
            }
        });
        let mut paths = self.opened[start..].to_vec();
        paths.sort();
        paths
    }

    fn plug(&mut self, path: &str, name: &'static str, keys: bool) {
        self.hardware.insert(path.into(), (name, keys));
    }

    fn reading(&self) -> Vec<&str> {
        let mut paths: Vec<_> = self
            .devices
            .iter()
            .map(|(path, _)| path.to_str().unwrap())
            .collect();
        paths.sort();
        paths
    }
}

fn node(path: &str, ino: u64, ctime: i64) -> (PathBuf, Stamp) {
    (
        path.into(),
        Stamp {
            ino,
            rdev: 13 << 8,
            mode: 0o660,
            ctime: (ctime, 0),
        },
    )
}

const PASS: Duration = Duration::from_secs(2);

#[test]
fn an_unchanged_directory_opens_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut bench = Bench::default();
    for (file, name, keys) in [
        ("event0", "Keyboard", true),
        ("event1", "Mouse", false),
        ("event2", "Hark Virtual Keyboard", true),
        ("js0", "Joystick", true),
        ("mice", "Mice", false),
    ] {
        let path = dir.path().join(file);
        std::fs::write(&path, "").unwrap();
        bench.hardware.insert(path, (name, keys));
    }
    let now = Instant::now();
    let first = bench.pass(list(dir.path()).unwrap(), now);
    assert_eq!(first.len(), 3, "event nodes only: {first:?}");
    assert_eq!(bench.devices.len(), 1);

    for n in 1..=100 {
        let opened = bench.pass(list(dir.path()).unwrap(), now + PASS * n);
        assert!(opened.is_empty(), "pass {n} opened {opened:?}");
    }
    assert_eq!(bench.devices.len(), 1);
}

#[test]
fn a_keyboard_plugged_in_later_is_the_only_node_opened() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("event0"), dir.path().join("event1"));
    let mut bench = Bench::default();
    bench.hardware.insert(old.clone(), ("Keyboard", true));
    bench.hardware.insert(new.clone(), ("USB Keyboard", true));
    std::fs::write(&old, "").unwrap();
    let now = Instant::now();
    bench.pass(list(dir.path()).unwrap(), now);

    std::fs::write(&new, "").unwrap();
    assert_eq!(bench.pass(list(dir.path()).unwrap(), now + PASS), [new]);
    // The keyboard already open kept its handle, and any edges queued in it.
    assert_eq!(bench.devices[0], (old.clone(), 1));
    assert_eq!(bench.devices.len(), 2);

    // And unplugging it again opens nothing and leaves the first alone.
    std::fs::remove_file(dir.path().join("event1")).unwrap();
    assert!(bench
        .pass(list(dir.path()).unwrap(), now + PASS * 2)
        .is_empty());
    assert_eq!(bench.devices, [(old, 1)]);
}

#[test]
fn a_permission_change_is_visible_in_the_listing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("event0");
    std::fs::write(&path, "").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut bench = Bench::default();
    let now = Instant::now();
    bench.pass(list(dir.path()).unwrap(), now);
    assert!(bench.devices.is_empty());

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660)).unwrap();
    bench.hardware.insert(path.clone(), ("Keyboard", true));
    // Same instant: the change itself triggers the retry, not the timer.
    assert_eq!(bench.pass(list(dir.path()).unwrap(), now), [path]);
    assert_eq!(bench.devices.len(), 1);
}

#[test]
fn a_node_that_will_not_open_is_retried_on_the_next_pass() {
    let mut bench = Bench::default();
    let now = Instant::now();
    bench.pass(vec![node("event0", 1, 0)], now);
    bench.plug("event0", "Keyboard", true);
    // Nothing about the node changed, as when the failure was ours.
    bench.pass(vec![node("event0", 1, 0)], now + PASS);
    assert_eq!(bench.reading(), ["event0"]);
}

#[test]
fn retries_of_an_unreadable_node_are_bounded_but_never_stop() {
    let mut bench = Bench::default();
    let start = Instant::now();
    let passes_per_hour = 1800;
    for n in 0..passes_per_hour {
        bench.pass(vec![node("event0", 1, 0)], start + PASS * n);
    }
    let opens = bench.opened.len();
    assert!((60..=70).contains(&opens), "{opens} opens in an hour");

    bench.plug("event0", "Keyboard", true);
    bench.pass(
        vec![node("event0", 1, 0)],
        start + PASS * passes_per_hour + RETRY_MAX,
    );
    assert_eq!(bench.reading(), ["event0"]);
}

#[test]
fn a_replug_under_the_same_name_replaces_the_stale_handle() {
    let mut bench = Bench::default();
    bench.plug("event0", "Keyboard", true);
    let now = Instant::now();
    bench.pass(vec![node("event0", 1, 0)], now);
    assert_eq!(bench.pass(vec![node("event0", 2, 5)], now + PASS).len(), 1);
    assert_eq!(bench.devices, [(PathBuf::from("event0"), 2)]);
}

#[test]
fn a_name_that_changes_hands_is_judged_again() {
    let mut bench = Bench::default();
    bench.plug("event0", "Mouse", false);
    bench.plug("event1", "Keyboard", true);
    let now = Instant::now();
    bench.pass(vec![node("event0", 1, 0), node("event1", 2, 0)], now);
    assert_eq!(bench.reading(), ["event1"]);

    bench.plug("event0", "Keyboard", true);
    bench.plug("event1", "Hark Virtual Keyboard", true);
    bench.pass(vec![node("event0", 3, 5), node("event1", 4, 5)], now + PASS);
    assert_eq!(
        bench.reading(),
        ["event0"],
        "our own keyboard is never read"
    );
}

#[test]
fn udev_touching_a_node_rechecks_a_rejected_one_and_keeps_an_open_one() {
    let mut bench = Bench::default();
    bench.plug("event0", "Keyboard", true);
    bench.plug("event1", "Media keys", false);
    let now = Instant::now();
    bench.pass(vec![node("event0", 1, 0), node("event1", 2, 0)], now);

    // A udev keymap can turn an unmappable device into a usable one.
    bench.plug("event1", "Media keys", true);
    let touched = vec![node("event0", 1, 9), node("event1", 2, 9)];
    assert_eq!(
        bench.pass(touched.clone(), now + PASS),
        [PathBuf::from("event1")]
    );
    assert_eq!(bench.reading(), ["event0", "event1"]);
    assert!(bench.pass(touched, now + PASS * 2).is_empty());
}

#[test]
fn a_device_that_stops_working_is_reopened_if_its_node_survives() {
    let mut bench = Bench::default();
    bench.plug("event0", "Keyboard", true);
    let listing = vec![node("event0", 1, 0)];
    let now = Instant::now();
    bench.pass(listing.clone(), now);

    // What the loop does on ENODEV or a hangup.
    bench.nodes.mark_failed(Path::new("event0"), now);
    bench.devices.clear();
    assert!(bench.pass(listing.clone(), now).is_empty(), "no hot retry");
    bench.pass(listing, now + PASS);
    assert_eq!(bench.devices, [(PathBuf::from("event0"), 2)]);

    // Gone for good: forgotten, never retried.
    bench.nodes.mark_failed(Path::new("event0"), now);
    bench.devices.clear();
    assert!(bench.pass(Vec::new(), now + PASS * 2).is_empty());
    assert!(bench.nodes.known.is_empty());
}

#[test]
fn a_suspend_that_re_enumerates_everything_settles_in_one_pass() {
    let mut bench = Bench::default();
    for path in ["event0", "event1", "event7", "event8"] {
        bench.plug(path, "Keyboard", true);
    }
    let now = Instant::now();
    bench.pass(vec![node("event0", 1, 0), node("event1", 2, 0)], now);
    let resumed = vec![node("event7", 7, 9), node("event8", 8, 9)];
    assert_eq!(bench.pass(resumed.clone(), now + PASS).len(), 2);
    assert_eq!(bench.reading(), ["event7", "event8"]);
    assert!(bench.pass(resumed, now + PASS * 2).is_empty());
}

#[test]
fn a_missing_directory_is_empty_and_an_unlistable_one_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(list(&dir.path().join("gone")).unwrap().is_empty());
    let file = dir.path().join("not-a-directory");
    std::fs::write(&file, "").unwrap();
    assert!(list(&file).is_err());
    // A node that vanished between listing and stat is skipped.
    std::os::unix::fs::symlink("nowhere", dir.path().join("event0")).unwrap();
    assert!(list(dir.path()).unwrap().is_empty());
}
