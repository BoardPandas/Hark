//! A lock named by the caller, through the public API only.
//!
//! Every lock here has a throwaway name (a fresh temp folder on Unix; the pid
//! and a counter on Windows), so these tests never contend with an installed
//! Hark or with each other.

/// Where one test's locks live: a Windows name prefix, or a Unix temp folder.
struct Scope {
    #[cfg(unix)]
    dir: tempfile::TempDir,
    #[cfg(windows)]
    prefix: String,
}

impl Scope {
    fn new() -> Self {
        #[cfg(unix)]
        {
            Self {
                dir: tempfile::tempdir().expect("tempdir"),
            }
        }
        #[cfg(windows)]
        {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            Self {
                prefix: format!(
                    r"Local\Hark-SingleInstance-it-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ),
            }
        }
    }

    fn claim(&self, lock: &str) -> Option<hark_single_instance::InstanceGuard> {
        #[cfg(unix)]
        let claimed =
            hark_single_instance::acquire_at(&self.dir.path().join(lock).join("app.lock"));
        #[cfg(windows)]
        let claimed = hark_single_instance::acquire_named(&format!("{}-{lock}", self.prefix));
        claimed.expect("the lock check itself must not fail")
    }

    fn probe(&self, lock: &str) -> bool {
        #[cfg(unix)]
        let held = hark_single_instance::is_held_at(&self.dir.path().join(lock).join("app.lock"));
        #[cfg(windows)]
        let held = hark_single_instance::is_held_named(&format!("{}-{lock}", self.prefix));
        held.expect("the probe itself must not fail")
    }
}

#[test]
fn a_caller_named_lock_admits_one_holder_until_it_is_released() {
    let scope = Scope::new();
    let first = scope.claim("a").expect("a fresh lock is free");
    // On Unix, flock belongs to the open file description. Opening the file
    // again in this process contends just as a second process would.
    assert!(
        scope.claim("a").is_none(),
        "a second claim on the same name must see the first"
    );
    drop(first);
    assert!(
        scope.claim("a").is_some(),
        "dropping the guard must free the lock for the next claim"
    );
}

#[test]
fn locks_with_different_names_do_not_contend() {
    let scope = Scope::new();
    let _a = scope.claim("a").expect("a fresh lock is free");
    assert!(
        scope.claim("b").is_some(),
        "a lock under another name must be independent"
    );
}

#[test]
fn a_probe_reports_a_caller_named_lock_without_taking_it() {
    let scope = Scope::new();
    assert!(!scope.probe("a"), "nobody holds a fresh lock");
    let holder = scope
        .claim("a")
        .expect("a probe must leave a free lock free");
    assert!(scope.probe("a"), "the probe must see the holder");
    assert!(!scope.probe("b"), "a lock under another name is not held");
    assert!(
        scope.claim("a").is_none(),
        "the probe must leave the holder holding"
    );
    drop(holder);
    assert!(!scope.probe("a"), "a released lock is not held");
}
