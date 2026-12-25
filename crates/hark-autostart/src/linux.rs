use super::{Error, HIDDEN_FLAG, RUN_VALUE_NAME};
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, MetadataExt};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const MANAGED: &str = "X-Hark-Managed=true";
const LINK_PREFIX: &str = "login-executable-";

struct Login {
    entry: PathBuf,
    link_dir: PathBuf,
}

impl Login {
    fn paths() -> Result<Self, Error> {
        // hark-config applies the absolute XDG_CONFIG_HOME / HOME fallback
        // rules, then appends "hark". Autostart is its sibling.
        let app = hark_config::default_config_dir()
            .filter(|dir| dir.is_absolute())
            .ok_or(Error::NoConfigDir)?;
        let entry = app
            .parent()
            .ok_or(Error::NoConfigDir)?
            .join("autostart/hark.desktop");
        // A custom config home may itself contain the problem characters.
        let dir = if needs_alias(&app) {
            hark_config::default_data_dir()
                .filter(|dir| dir.is_absolute() && !needs_alias(dir))
                .unwrap_or(app)
        } else {
            app
        };
        Ok(Self {
            entry,
            link_dir: dir,
        })
    }

    fn read(&self) -> io::Result<Option<String>> {
        match fs::symlink_metadata(&self.entry) {
            Ok(meta) if meta.is_file() => fs::read_to_string(&self.entry).map(Some),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "not a regular file",
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn matches(&self, entry: &str, exe: &Path) -> bool {
        if needs_alias(exe) {
            self.registered_link(entry)
                .and_then(|link| fs::read_link(link).ok())
                .is_some_and(|target| target == exe)
        } else {
            has_command(entry, exe)
        }
    }

    // The desktop file is editable. Only accept our generated basename in
    // the private app directory, never a path supplied by the entry.
    fn registered_link(&self, entry: &str) -> Option<PathBuf> {
        let name = main_fields(entry).find_map(|line| line.strip_prefix("X-Hark-Alias="))?;
        let suffix = name.strip_prefix(LINK_PREFIX)?;
        if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        let link = self.link_dir.join(name);
        has_command(entry, &link).then_some(link)
    }

    fn apply(&self, exe: Option<&Path>) -> io::Result<()> {
        let old = self.read()?;
        let entry = old.as_deref().unwrap_or_default();
        if exe.is_some_and(|exe| self.matches(entry, exe)) {
            return Ok(());
        }
        // The public XDG location can already hold the user's own launcher
        // or a Hidden=true override. The filename alone doesn't imply ownership.
        if old.is_some() && !main_fields(entry).any(|line| line == MANAGED) {
            return if exe.is_none() {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "user-managed entry",
                ))
            };
        }

        if let Some(exe) = exe {
            self.write(exe, old.as_deref())?;
        } else if old.is_some() {
            fs::remove_file(&self.entry)?;
        }
        // Retire the previous link only after the desktop change succeeds,
        // and only if the user hasn't repointed it in the meantime.
        if let Some(link) = self.registered_link(entry) {
            if fs::read_link(&link).is_ok_and(|target| {
                let original = original_command(&target);
                main_fields(entry).any(|line| line == original)
            }) {
                fs::remove_file(link)?;
            }
        }
        Ok(())
    }

    fn write(&self, exe: &Path, previous: Option<&str>) -> io::Result<()> {
        let dir = self
            .entry
            .parent()
            .expect("entry has an autostart directory");
        fs::create_dir_all(dir)?;
        let mut file = NamedTempFile::new_in(dir)?;
        // Each new link has its own name, so an orphan or user-owned link
        // never blocks a retry. Dropping the guard rolls back a failed write.
        let link = needs_alias(exe).then(|| self.new_link(exe)).transpose()?;
        let command = if let Some(link) = &link {
            let name = link.path().file_name().expect("generated link name");
            format!(
                "{}\nX-Hark-Alias={}\n{}",
                exec_line(link.path()),
                name.to_string_lossy(),
                original_command(exe)
            )
        } else {
            exec_line(exe)
        };
        if let Some(entry) = previous {
            file.write_all(update_command(entry, &command).as_bytes())?;
            file.persist(&self.entry)
        } else {
            file.write_all(desktop_entry(&command).as_bytes())?;
            file.persist_noclobber(&self.entry)
        }
        .map_err(|e| e.error)?;
        if let Some(link) = link {
            link.keep().map_err(|e| e.error)?;
        }
        Ok(())
    }

    // Some systemd XDG generators parse backslashes yet again or reject
    // quotes in argv[0]. Give both them and GIO a plain executable name,
    // without passing the path through a shell.
    fn new_link(&self, exe: &Path) -> io::Result<NamedTempFile<()>> {
        if needs_alias(&self.link_dir) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "neither the config nor the data directory can hold a desktop-safe login link",
            ));
        }
        fs::create_dir_all(&self.link_dir)?;
        tempfile::Builder::new()
            .prefix(LINK_PREFIX)
            .make_in(&self.link_dir, |path| symlink(exe, path))
    }

    fn error(&self, source: io::Error) -> Error {
        Error::DesktopFile {
            path: self.entry.clone(),
            source,
        }
    }
}

fn main_fields(entry: &str) -> impl Iterator<Item = &str> {
    entry
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
}

// A path repair must leave desktop policy (Hidden, GNOME's enabled flag,
// OnlyShowIn, etc.) and any separate desktop actions intact.
fn update_command(entry: &str, command: &str) -> String {
    let mut updated = String::new();
    let mut main = false;
    for line in entry.lines() {
        if line.trim_start().starts_with('[') {
            main = line.trim() == "[Desktop Entry]";
        } else if main
            && line.split_once('=').is_some_and(|(key, _)| {
                matches!(
                    key.trim(),
                    "Exec" | "X-Hark-Alias" | "X-Hark-Exec" | "X-Hark-PathBytes"
                )
            })
        {
            continue;
        }
        updated.push_str(line);
        updated.push('\n');
        if main && line.trim() == MANAGED {
            updated.push_str(command);
            updated.push('\n');
        }
    }
    updated
}

fn has_command(entry: &str, path: &Path) -> bool {
    main_fields(entry).find(|line| line.starts_with("Exec=")) == Some(&exec_line(path))
}

fn current_exe() -> Result<PathBuf, Error> {
    // Linux appends " (deleted)" to /proc/self/exe when a package upgrade
    // unlinks the running inode. A real filename may end that way too.
    let path = std::env::current_exe().map_err(Error::Exe)?;
    let Some(original) = path.as_os_str().as_bytes().strip_suffix(b" (deleted)") else {
        return Ok(path);
    };
    let running = fs::metadata("/proc/self/exe").map_err(Error::Exe)?;
    if fs::metadata(&path).is_ok_and(|m| (m.dev(), m.ino()) == (running.dev(), running.ino())) {
        return Ok(path);
    }
    let replacement = PathBuf::from(std::ffi::OsStr::from_bytes(original));
    let meta = fs::metadata(&replacement).map_err(Error::Exe)?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 {
        return Err(Error::Exe(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no executable replacement",
        )));
    }
    Ok(replacement)
}

pub(super) fn reconcile(enabled: bool) -> Result<(), Error> {
    let login = Login::paths()?;
    let exe = enabled.then(current_exe).transpose()?;
    login.apply(exe.as_deref()).map_err(|e| login.error(e))
}

pub(super) fn is_enabled() -> Result<bool, Error> {
    let login = Login::paths()?;
    let Some(entry) = login.read().map_err(|e| login.error(e))? else {
        return Ok(false);
    };
    Ok(login.matches(&entry, &current_exe()?))
}

fn needs_alias(path: &Path) -> bool {
    path.to_str().is_none_or(|s| {
        s.chars()
            .any(|ch| ch.is_control() || matches!(ch, '"' | '\'' | '`' | '$' | '\\' | '='))
    })
}

fn original_command(exe: &Path) -> String {
    // Non-UTF-8 paths must not compare equal via a replacement character,
    // and control bytes cannot be stored literally in a desktop file.
    if exe.to_str().is_none_or(|s| s.chars().any(char::is_control)) {
        format!("X-Hark-PathBytes={:02x?}", exe.as_os_str().as_bytes())
    } else {
        format!("X-Hark-{}", exec_line(exe))
    }
}

fn desktop_entry(command: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={RUN_VALUE_NAME}\n\
         Comment=Push-to-talk voice dictation\n\
         {command}\n\
         Icon=hark\n\
         Terminal=false\n\
         Categories=Utility;AudioVideo;\n\
         X-GNOME-Autostart-enabled=true\n\
         {MANAGED}\n"
    )
}

fn exec_line(exe: &Path) -> String {
    let path = exe.to_string_lossy();
    // GIO and systemd check argv[0] *before* expanding %% to %. Use a
    // fixed program for those paths so the expansion happens on an argument.
    let prefix = if path.contains('%') {
        "/usr/bin/env -- "
    } else {
        ""
    };
    let mut escaped = String::new();
    for ch in path.chars() {
        // Desktop string decoding precedes Exec argument unquoting.
        match ch {
            '\\' => escaped.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                escaped.push_str(r"\\");
                escaped.push(ch);
            }
            '%' => escaped.push_str("%%"),
            _ => escaped.push(ch),
        }
    }
    format!("Exec={prefix}\"{escaped}\" {HIDDEN_FLAG}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    fn fixture(root: &Path) -> Login {
        Login {
            entry: root.join("autostart/hark.desktop"),
            link_dir: root.join("hark"),
        }
    }

    #[test]
    fn xdg_registration_and_live_upgrade() {
        // Copy this test binary, both to isolate the process environment
        // and to let Linux really unlink the running executable.
        const FIXTURE: &str = "HARK_AUTOSTART_TEST_ROOT";
        if let Some(root) = std::env::var_os(FIXTURE) {
            let root = PathBuf::from(root);
            let exe = std::env::current_exe().unwrap();
            assert_eq!(exe.parent(), Some(root.as_path()));
            assert_eq!(std::env::var_os("HOME").as_deref(), Some(root.as_os_str()));
            assert!(exe.ends_with("hark") || exe.ends_with("hark (deleted)"));
            let base = if root.join("custom").is_dir() {
                root.join("custom")
            } else {
                root.join(".config")
            };
            let path = base.join("autostart/hark.desktop");
            assert_eq!(Login::paths().unwrap().entry, path);
            let legacy = base.join("hark/autostart/hark.desktop");
            fs::create_dir_all(legacy.parent().unwrap()).unwrap();
            fs::write(&legacy, "legacy").unwrap();

            assert!(!is_enabled().unwrap());
            reconcile(true).unwrap();
            let saved = fs::read_to_string(&path).unwrap();
            assert!(saved.contains(&format!("\nExec=\"{}\" --hidden\n", exe.display())));
            assert!(is_enabled().unwrap());

            // No replacement, or one that isn't executable yet, must leave
            // the existing login registration intact.
            fs::remove_file(&exe).unwrap();
            assert!(matches!(reconcile(true), Err(Error::Exe(_))));
            fs::write(&exe, b"replacement").unwrap();
            assert!(matches!(reconcile(true), Err(Error::Exe(_))));
            assert_eq!(fs::read_to_string(&path).unwrap(), saved);
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
            assert!(is_enabled().unwrap());
            reconcile(true).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), saved);
            reconcile(false).unwrap();
            reconcile(false).unwrap();
            assert!(!path.exists());
            assert_eq!(fs::read_to_string(legacy).unwrap(), "legacy");
            return;
        }

        for xdg in [None, Some("relative"), Some(""), Some("custom")] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let exe = root.join(if xdg == Some("custom") {
                "hark (deleted)"
            } else {
                "hark"
            });
            fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
            let mut cmd = Command::new(exe);
            cmd.args(["--exact", "imp::tests::xdg_registration_and_live_upgrade"])
                .current_dir(&root)
                .env(FIXTURE, &root)
                .env("HOME", &root)
                .env("XDG_DATA_HOME", root.join("data"))
                .env_remove("XDG_CONFIG_HOME");
            match xdg {
                Some("custom") => {
                    fs::create_dir(root.join("custom")).unwrap();
                    cmd.env("XDG_CONFIG_HOME", root.join("custom"));
                }
                Some(value) => {
                    cmd.env("XDG_CONFIG_HOME", value);
                }
                None => (),
            }
            let output = cmd.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{output:?}"
            );
        }
    }

    #[test]
    fn exec_encodes_both_layers_and_protects_literal_field_codes() {
        assert_eq!(
            exec_line(Path::new("/opt/Hark Beta/hark")),
            r#"Exec="/opt/Hark Beta/hark" --hidden"#
        );
        assert_eq!(
            exec_line(Path::new(r#"/u/$IT/a"b/`c`/d\e/hark"#)),
            r#"Exec="/u/\\$IT/a\\"b/\\`c\\`/d\\\\e/hark" --hidden"#
        );
        assert_eq!(
            exec_line(Path::new("/opt/100%free/%u %%/hark")),
            r#"Exec=/usr/bin/env -- "/opt/100%%free/%%u %%%%/hark" --hidden"#
        );
        let entry = desktop_entry(&exec_line(Path::new("/usr/bin/hark")));
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\nName=Hark\n"));
        assert!(entry.contains("\nExec=\"/usr/bin/hark\" --hidden\n"));
        assert!(entry.ends_with('\n'));
    }

    #[test]
    fn special_paths_round_trip_and_managed_links_follow_moves() {
        let temp = tempfile::tempdir().unwrap();
        let login = fixture(temp.path());
        for name in ["$x", r"a\b", "a\"b", "`c`", "f=100%free", "d\nHidden=true"] {
            let exe = temp.path().join(name);
            fs::write(&exe, name).unwrap();
            login.apply(Some(&exe)).unwrap();
            login.apply(Some(&exe)).unwrap();
            let entry = login.read().unwrap().unwrap();
            assert!(login.matches(&entry, &exe));
            let link = login.registered_link(&entry).unwrap();
            assert_eq!(fs::read_link(link).unwrap(), exe);
            assert_eq!(fs::read_dir(&login.link_dir).unwrap().count(), 1);
            assert!(!entry.contains("\nHidden=true"));
        }
        login.apply(Some(Path::new("/usr/bin/hark"))).unwrap();
        assert_eq!(fs::read_dir(&login.link_dir).unwrap().count(), 0);
        login.apply(Some(Path::new("/opt/$IT/hark"))).unwrap();
        login.apply(None).unwrap();
        assert_eq!(fs::read_dir(&login.link_dir).unwrap().count(), 0);
        assert!(!login.entry.exists());
    }

    #[test]
    fn moving_hark_preserves_desktop_disable_flags_and_other_actions() {
        let temp = tempfile::tempdir().unwrap();
        let login = fixture(temp.path());
        let old = Path::new("/opt/hark");
        login.apply(Some(old)).unwrap();
        let entry = login.read().unwrap().unwrap().replace(
            "X-GNOME-Autostart-enabled=true",
            "X-GNOME-Autostart-enabled=false\nHidden=true\nOnlyShowIn=KDE;",
        );
        let action = "[Desktop Action Help]\nExec=\"/opt/help\"\n";
        let disabled = entry + action;
        fs::write(&login.entry, &disabled).unwrap();
        login.apply(Some(old)).unwrap();
        assert_eq!(login.read().unwrap().unwrap(), disabled);

        for exe in [Path::new("/opt/$IT/hark"), Path::new("/usr/bin/hark")] {
            login.apply(Some(exe)).unwrap();
            let entry = login.read().unwrap().unwrap();
            assert!(login.matches(&entry, exe));
            assert_eq!(
                main_fields(&entry)
                    .filter(|l| l.starts_with("Exec="))
                    .count(),
                1
            );
            assert!(entry.contains("X-GNOME-Autostart-enabled=false\nHidden=true\nOnlyShowIn=KDE;"));
            assert!(!entry.contains("X-GNOME-Autostart-enabled=true"));
            assert!(entry.ends_with(action));
        }
    }

    #[test]
    fn failed_install_rolls_back_only_the_new_link() {
        let temp = tempfile::tempdir().unwrap();
        let login = fixture(temp.path());
        let exe = Path::new("/opt/$IT/hark");
        // Another launcher appeared after the initial check. The
        // no-clobber install fails after the new link has been created.
        fs::create_dir_all(login.entry.parent().unwrap()).unwrap();
        fs::write(&login.entry, "user launcher").unwrap();
        assert_eq!(
            login.write(exe, None).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_dir(&login.link_dir).unwrap().count(), 0);
        assert_eq!(login.read().unwrap().unwrap(), "user launcher");
        fs::remove_file(&login.entry).unwrap();
        login.apply(Some(exe)).unwrap();
        assert!(login.matches(&login.read().unwrap().unwrap(), exe));
    }

    #[test]
    fn missing_desktop_file_does_not_block_restarting_or_claim_the_orphan() {
        let temp = tempfile::tempdir().unwrap();
        let login = fixture(temp.path());
        let exe = Path::new("/opt/$IT/hark");
        login.apply(Some(exe)).unwrap();
        let orphan = login
            .registered_link(&login.read().unwrap().unwrap())
            .unwrap();
        fs::remove_file(&login.entry).unwrap();
        login.apply(Some(exe)).unwrap();
        let entry = login.read().unwrap().unwrap();
        assert!(login.matches(&entry, exe));
        assert_ne!(login.registered_link(&entry).unwrap(), orphan);
        login.apply(None).unwrap();
        assert_eq!(fs::read_link(orphan).unwrap(), exe);
    }

    #[test]
    fn disabling_leaves_a_repurposed_login_link_alone() {
        let temp = tempfile::tempdir().unwrap();
        let login = fixture(temp.path());
        let exe = Path::new("/opt/$IT/hark");
        login.apply(Some(exe)).unwrap();
        let alias = login
            .registered_link(&login.read().unwrap().unwrap())
            .unwrap();
        fs::remove_file(&alias).unwrap();
        let user_target = temp.path().join("other");
        symlink(&user_target, &alias).unwrap();
        assert!(!login.matches(&login.read().unwrap().unwrap(), exe));
        login.apply(None).unwrap();
        assert_eq!(fs::read_link(alias).unwrap(), user_target);
        assert!(!login.entry.exists());
    }

    #[test]
    fn user_entries_and_links_are_never_overwritten_or_removed() {
        let temp = tempfile::tempdir().unwrap();
        let login = fixture(temp.path());
        let exe = Path::new("/opt/$IT/hark");
        fs::create_dir_all(login.entry.parent().unwrap()).unwrap();
        fs::write(&login.entry, "[Desktop Entry]\nHidden=true\n").unwrap();
        assert!(login.apply(Some(exe)).is_err());
        login.apply(None).unwrap();
        assert_eq!(
            fs::read_to_string(&login.entry).unwrap(),
            "[Desktop Entry]\nHidden=true\n"
        );

        let other = temp.path().join("other");
        fs::rename(&login.entry, &other).unwrap();
        symlink(&other, &login.entry).unwrap();
        assert!(login.apply(Some(exe)).is_err());
        assert!(login.apply(None).is_err());
        assert_eq!(fs::read_link(&login.entry).unwrap(), other);
        assert_eq!(
            fs::read_to_string(&other).unwrap(),
            "[Desktop Entry]\nHidden=true\n"
        );

        fs::remove_file(&login.entry).unwrap();
        fs::create_dir_all(&login.link_dir).unwrap();
        let alias = login.link_dir.join("login-executable");
        symlink(&other, &alias).unwrap();
        login.apply(Some(exe)).unwrap();
        login.apply(None).unwrap();
        assert_eq!(fs::read_link(alias).unwrap(), other);
    }
}
