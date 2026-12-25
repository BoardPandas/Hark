//! Which `/dev/input/event*` nodes the Linux hook has already looked at, so
//! its hotplug check opens only what is new. Pure bookkeeping plus one
//! directory listing: the caller supplies the opener, which is what lets the
//! tests count opens without any input hardware.
//!
//! **Why opens are rationed.** Closing an evdev node waits for a kernel RCU
//! grace period (tens of milliseconds, more on a loaded machine), and the
//! thread that would wait is the one reading push-to-talk edges. Reopening
//! every node on each pass delayed key presses and releases by the sum of
//! those waits. Listing and `stat`ing the nodes costs well under a millisecond
//! and never enters the input driver.

use std::collections::HashMap;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// First wait before retrying a node that would not open. Shorter than the gap
/// between passes, so the next pass always retries.
const RETRY_MIN: Duration = Duration::from_secs(1);

/// Longest wait between retries. Never "give up": a transient failure such as
/// running out of file descriptors leaves no trace on the node to react to.
const RETRY_MAX: Duration = Duration::from_secs(60);

/// What `stat` says about a node. The first two fields identify the device: a
/// replug creates a new inode even when it reuses the `eventN` name. The rest
/// changes when udev touches the node (permissions, ACLs, a re-trigger), which
/// is a reason to ask again about a node we could not or did not want to read,
/// but never a reason to close a keyboard that is working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub(crate) ino: u64,
    pub(crate) rdev: u64,
    pub(crate) mode: u32,
    pub(crate) ctime: (i64, i64),
}

impl Stamp {
    fn same_device(&self, other: &Stamp) -> bool {
        (self.ino, self.rdev) == (other.ino, other.rdev)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Open, and in the caller's device list.
    Open,
    /// Opened once and not ours to read: a mouse, or Hark's own keyboard.
    Rejected,
    /// Would not open, or stopped working. Tried again at `at`.
    Retry { at: Instant, wait: Duration },
}

/// Every event node seen in the last listing, and what became of it.
#[derive(Debug, Default)]
pub(crate) struct Nodes {
    known: HashMap<PathBuf, (Stamp, Status)>,
}

/// List the event nodes in `dir` without opening any of them.
///
/// A missing directory is an empty one (devtmpfs removes `/dev/input` with its
/// last node). Any other failure is an error rather than a short list, because
/// a short list would drop keyboards that are still attached.
pub(crate) fn list(dir: &Path) -> io::Result<Vec<(PathBuf, Stamp)>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut nodes = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_name().as_encoded_bytes().starts_with(b"event") {
            continue;
        }
        let path = entry.path();
        // Follows symlinks, as opening the path does.
        let meta = match std::fs::metadata(&path) {
            Ok(meta) => meta,
            // Unplugged between the listing and the stat.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        nodes.push((
            path,
            Stamp {
                ino: meta.ino(),
                rdev: meta.rdev(),
                mode: meta.mode(),
                ctime: (meta.ctime(), meta.ctime_nsec()),
            },
        ));
    }
    Ok(nodes)
}

impl Nodes {
    /// Bring `devices` in line with `listing`: drop nodes that vanished or were
    /// replaced, and call `open` for those not yet settled. `open` answers
    /// `Ok(None)` for a device that is not a keyboard we should read.
    /// Returns whether `devices` changed.
    ///
    /// The listing must predate the call: a node that udev touches while it is
    /// being opened then differs from its recorded stamp on the next pass.
    pub(crate) fn update<D>(
        &mut self,
        listing: Vec<(PathBuf, Stamp)>,
        devices: &mut Vec<(PathBuf, D)>,
        now: Instant,
        mut open: impl FnMut(&Path) -> io::Result<Option<D>>,
    ) -> bool {
        let mut previous = std::mem::take(&mut self.known);
        let mut added = Vec::new();
        for (path, stamp) in listing {
            let seen = previous
                .remove(&path)
                .filter(|(old, _)| old.same_device(&stamp));
            let status = match seen {
                Some((_, Status::Open)) => Status::Open,
                Some((old, Status::Rejected)) if old == stamp => Status::Rejected,
                Some((old, Status::Retry { at, wait })) if old == stamp && now < at => {
                    Status::Retry { at, wait }
                }
                other => match open(&path) {
                    Ok(Some(device)) => {
                        added.push((path.clone(), device));
                        Status::Open
                    }
                    Ok(None) => Status::Rejected,
                    Err(e) => {
                        let wait = match other {
                            Some((old, Status::Retry { wait, .. })) if old == stamp => {
                                (wait * 2).min(RETRY_MAX)
                            }
                            _ => {
                                // Once per state of the node, not per retry.
                                log::debug!("hark-hotkey: cannot read {}: {e}", path.display());
                                RETRY_MIN
                            }
                        };
                        Status::Retry {
                            at: now + wait,
                            wait,
                        }
                    }
                },
            };
            self.known.insert(path, (stamp, status));
        }

        // `added` is still separate, so a replaced node's stale handle goes
        // here even though its path is known again.
        let before = devices.len();
        devices.retain(|(path, _)| {
            matches!(self.known.get(path), Some((_, Status::Open)))
                && !added.iter().any(|(new, _)| new == path)
        });
        let changed = devices.len() != before || !added.is_empty();
        devices.append(&mut added);
        changed
    }

    /// Record that an open device stopped working, so the node is opened again
    /// if it outlives the failure. The caller drops the device itself.
    pub(crate) fn mark_failed(&mut self, path: &Path, now: Instant) {
        if let Some((_, status)) = self.known.get_mut(path) {
            *status = Status::Retry {
                at: now + RETRY_MIN,
                wait: RETRY_MIN,
            };
        }
    }
}

#[cfg(test)]
#[path = "evdev_nodes_tests.rs"]
mod tests;
