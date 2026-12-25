//! Inno Setup's loader is still running when [Run] starts the new Hark.
//! Target only this installed version's exact staging path, never a wildcard
//! sweep, and leave the file alone until an exclusive open succeeds.

use std::io;
use std::path::{Path, PathBuf};

fn installer(exe: &Path, version: &str) -> Option<PathBuf> {
    if !exe.file_name()?.to_str()?.eq_ignore_ascii_case("Hark.exe") {
        return None;
    }
    let version = semver::Version::parse(version).ok()?;
    Some(exe.with_file_name(format!(
        "Hark-{version}{}.download",
        crate::WINDOWS_ASSET_SUFFIX
    )))
}

fn clean(
    path: &Path,
    mut remove: impl FnMut(&Path) -> io::Result<()>,
    mut wait: impl FnMut(),
) -> io::Result<()> {
    const RETRIES: usize = 60;
    for attempt in 0..=RETRIES {
        let result = std::fs::symlink_metadata(path).and_then(|metadata| {
            if !metadata.is_file() {
                return Ok(());
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
                if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    return Ok(());
                }
            }
            remove(path)
        });
        match result {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            // Access denied, sharing violation or lock violation.
            Err(e) if attempt < RETRIES && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => wait(),
            other => return other,
        }
    }
    unreachable!()
}

/// Run on a worker after acquiring the singleton. An early quit or a busy
/// file leaves the same exact path eligible at the next startup.
#[cfg(windows)]
pub fn clean_installer() -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let Some(path) = installer(&std::env::current_exe()?, env!("CARGO_PKG_VERSION")) else {
        return Ok(());
    };
    clean(
        &path,
        |path| {
            // Check exclusivity and request deletion on the same handle.
            // Never follow a link substituted after the metadata check.
            std::fs::OpenOptions::new()
                .access_mode(DELETE)
                .share_mode(0)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)
                .map(drop)
        },
        || std::thread::sleep(std::time::Duration::from_secs(1)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_only_targets_the_running_installers_download() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Hark.exe");
        let path = installer(&exe, "2.0.1").unwrap();
        assert_eq!(
            path,
            dir.path().join("Hark-2.0.1-windows-x64-setup.exe.download")
        );
        assert!(installer(&exe, "../other").is_none());
        assert!(installer(&dir.path().join("unrelated.exe"), "2.0.1").is_none());
        let other = installer(&exe, "2.0.2").unwrap();
        std::fs::write(&path, []).unwrap();
        std::fs::write(&other, []).unwrap();
        let mut attempts = 0;
        clean(
            &path,
            |p| {
                attempts += 1;
                if attempts == 1 {
                    return Err(io::Error::from_raw_os_error(32));
                }
                std::fs::remove_file(p)
            },
            || assert!(path.exists()),
        )
        .unwrap();
        assert_eq!(attempts, 2);
        assert!(!path.exists());
        assert!(other.exists());
    }

    #[test]
    fn cleanup_is_bounded_and_skips_missing_and_non_file_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("staged");
        for target in [path.as_path(), dir.path()] {
            clean(target, |_| panic!("not a file"), || panic!("no retry")).unwrap();
        }
        let mut waits = 0;
        std::fs::write(&path, []).unwrap();
        assert!(clean(
            &path,
            |_| Err(io::Error::from_raw_os_error(5)),
            || waits += 1
        )
        .is_err());
        assert_eq!(waits, 60);
        assert!(path.is_file());
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            clean(&link, |_| panic!("must skip links"), || panic!("no retry")).unwrap();
        }
    }
}
