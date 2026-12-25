use crate::{
    groq_migration, meeting, ConfigError, Migrations, Settings, CONFIG_VERSION, GROQ_RETIRED_IN,
};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// Hark has one process. Serialize its saves (including migration rewrites)
// and remember a failed startup read even if permissions recover before Save.
static FAILED_LOADS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

impl Settings {
    /// Parse settings from TOML text. Unknown keys are tolerated (forward
    /// compatibility); missing keys take defaults; the result is validated.
    pub fn from_toml(text: &str) -> Result<Settings, ConfigError> {
        Settings::parse(text).map(|(settings, _)| settings)
    }

    /// [`Settings::from_toml`], also reporting what the migration converted.
    pub(crate) fn parse(text: &str) -> Result<(Settings, Migrations), ConfigError> {
        let mut migrations = Migrations::default();
        // The Groq fix-up has to happen on the TOML tree: serde rejects the
        // retired kind outright. Text that is not TOML at all falls through,
        // so the real parse below is what reports it.
        let fixed = match text.parse::<toml::Table>() {
            Ok(mut root) if stamp(&root) < GROQ_RETIRED_IN => {
                let converted = groq_migration::migrate(&mut root);
                migrations.stt_from_groq = converted.stt;
                migrations.cleanup_from_groq = converted.cleanup;
                (converted.stt || converted.cleanup).then_some(root)
            }
            _ => None,
        };
        let mut settings: Settings = match fixed {
            Some(root) => root.try_into()?,
            None => toml::from_str(text)?,
        };
        // Before validation: the rest of the app must never see a half-migrated
        // model, and `version` is stamped to current so a later save cannot
        // re-trigger the migration.
        settings.spellbook.migrate();
        meeting::clamp(&mut settings.meeting);
        // Reads the file's own stamp, so it must run before the bump below.
        meeting::migrate(&mut settings.meeting, settings.version);
        // Only ever bump *up*. A stamp from the future belongs to a file some
        // newer Hark wrote; stamping it down here would make this build claim
        // authorship of a schema it does not understand, and the next save
        // would quietly downgrade the user's file.
        if settings.version < CONFIG_VERSION {
            settings.version = CONFIG_VERSION;
        }
        settings.validate()?;
        Ok((settings, migrations))
    }

    /// Load settings from a file, migrating an older schema in place.
    ///
    /// A missing file yields the first-run defaults.
    ///
    /// When the file predates [`CONFIG_VERSION`], the on-disk copy is backed
    /// up and rewritten in the new shape before this returns, so the migration
    /// happens once rather than on every launch. Both writes are best-effort:
    /// the returned settings are correct either way, and a config directory
    /// that cannot be written is not a reason to refuse to start.
    ///
    /// **If the backup cannot be written, the file is left alone.** The backup
    /// is what makes a bad mapping recoverable, so migrating without one would
    /// trade the user's only copy for a convenience.
    pub fn load(path: &Path) -> Result<Settings, ConfigError> {
        Settings::load_with_migrations(path).map(|(settings, _)| settings)
    }

    /// [`Settings::load`], also reporting the follow-ups the migration left
    /// for the caller (the keychain copy config cannot do itself).
    ///
    /// The report does not depend on whether the rewrite could be saved: the
    /// returned settings are migrated either way, so this session needs the
    /// follow-up either way.
    pub fn load_with_migrations(path: &Path) -> Result<(Settings, Migrations), ConfigError> {
        let mut failed = FAILED_LOADS.lock().unwrap_or_else(|e| e.into_inner());
        let result = Self::load_file(path);
        if result.is_err() {
            failed.insert(path.to_owned());
        } else {
            failed.remove(path);
        }
        result
    }

    fn load_file(path: &Path) -> Result<(Settings, Migrations), ConfigError> {
        let Some(bytes) = read_existing(path)? else {
            return Ok((Settings::default(), Migrations::default()));
        };
        let text = std::str::from_utf8(&bytes).map_err(|e| ConfigError::Io {
            path: path.display().to_string(),
            source: io::Error::new(io::ErrorKind::InvalidData, e),
        })?;
        let (settings, migrations) = Settings::parse(text).map_err(|error| {
            // TOML's error keeps the entire input, and even its message
            // can quote private values. Keep the location for the footer.
            let ConfigError::Parse(source) = error else {
                return error;
            };
            let location = source
                .span()
                .and_then(|span| text.get(..span.start))
                .map(|prefix| format!(" on line {}", prefix.matches('\n').count() + 1))
                .unwrap_or_default();
            ConfigError::Parse(serde::de::Error::custom(format!(
                "check TOML syntax and setting values{location}"
            )))
        })?;
        let from_version = Settings::version_of(text);
        if from_version < CONFIG_VERSION {
            settings.persist_migration(path, text, from_version);
        }
        Ok((settings, migrations))
    }

    /// The `version` stamp as written, before defaulting. Read from the raw
    /// text rather than the parsed struct because a file predating the stamp
    /// deserializes to the *current* value, which would hide the very
    /// migration this needs to detect.
    fn version_of(text: &str) -> u32 {
        text.parse::<toml::Table>().map(|t| stamp(&t)).unwrap_or(0)
    }

    /// Back up the pre-migration text, then rewrite the file in the new shape.
    /// Best-effort by design; see [`Settings::load`].
    fn persist_migration(&self, path: &Path, original: &str, from_version: u32) {
        // Version-stamped so repeated migrations never overwrite each other's
        // backups, unlike a single `.bak`.
        if let Err(e) = backup(path, &format!("v{from_version}"), original.as_bytes()) {
            log::warn!(
                "config schema v{from_version} -> v{CONFIG_VERSION}: backup failed ({e}); \
                 leaving the file as-is and migrating in memory only"
            );
            return;
        }
        // The loader already holds the save lock, validated this file and
        // backed it up. Do not re-enter the public save path.
        match self.to_toml().and_then(|text| replace(path, &text)) {
            Ok(()) => log::info!(
                "config migrated from schema v{from_version} to v{CONFIG_VERSION}; \
                 previous file kept alongside it"
            ),
            Err(e) => log::warn!("config schema migration could not be saved ({e})"),
        }
    }

    /// Serialize to TOML text. The version stamp always serializes, so
    /// every saved file is self-describing.
    pub fn to_toml(&self) -> Result<String, ConfigError> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// Validate, then write to `path`: parent dirs created, content written
    /// to a sibling temp file and renamed into place, so a crash mid-save
    /// can never leave a truncated config behind.
    /// If startup failed or the file has since become invalid, preserve
    /// the original bytes in a new sibling backup before replacing it.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate()?;
        let text = self.to_toml()?;
        let mut failed = FAILED_LOADS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| ConfigError::Write {
                path: dir.display().to_string(),
                source: e,
            })?;
        }
        if let Some(original) = read_existing(path)? {
            // Parse in memory only. Loading here could migrate the file.
            // Parser errors can quote private settings, so never log them.
            let current = std::str::from_utf8(&original).ok();
            if failed.contains(path) || current.is_none_or(|s| Self::from_toml(s).is_err()) {
                let saved = backup(path, "invalid", &original)?;
                log::warn!("config recovery copy saved to {}", saved.display());
            } else if let Some(version) = current
                .map(Self::version_of)
                .filter(|v| *v < CONFIG_VERSION)
            {
                // A previous migration may only have succeeded in memory.
                backup(path, &format!("v{version}"), &original)?;
            }
        }
        replace(path, &text)?;
        failed.remove(path);
        Ok(())
    }
}

fn read_existing(path: &Path) -> Result<Option<Vec<u8>>, ConfigError> {
    let read_err = |source| ConfigError::Io {
        path: path.display().to_string(),
        source,
    };
    // Only an absent directory entry is first run. In particular a broken
    // symlink also returns NotFound when read and must not be replaced.
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(read_err(e)),
        Ok(meta) if meta.is_symlink() => path.metadata().map_err(read_err)?,
        Ok(meta) => meta,
    };
    if !meta.is_file() {
        return Err(read_err(io::Error::other("expected a regular file")));
    }
    fs::read(path).map(Some).map_err(read_err)
}

fn backup(path: &Path, label: &str, original: &[u8]) -> Result<PathBuf, ConfigError> {
    write_new(&path.with_added_extension(label), "bak", original).map_err(|source| {
        ConfigError::Write {
            path: path.display().to_string(),
            source: io::Error::new(source.kind(), format!(
                "backup failed ({source}). The original is unchanged. Check disk space and folder permissions, then retry."
            )),
        }
    })
}

fn replace(path: &Path, text: &str) -> Result<(), ConfigError> {
    let write_err = |source| ConfigError::Write {
        path: path.display().to_string(),
        source,
    };
    let tmp = write_new(path, "tmp", text.as_bytes()).map_err(write_err)?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        write_err(e)
    })
}

// Claim the name atomically. Never truncate a previous backup or a temp
// file belonging to another writer.
fn write_new(base: &Path, extension: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);

    let mut path = base.with_added_extension(extension);
    let mut n = 0;
    loop {
        let mut file = match options.open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && path.is_file() => {
                n += 1;
                path = base.with_added_extension(format!("{n}.{extension}"));
                continue;
            }
            Err(e) => return Err(e),
        };
        if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        return Ok(path);
    }
}

/// The `version` stamp of a parsed file; 0 when absent (pre-stamp files).
fn stamp(root: &toml::Table) -> u32 {
    root.get("version")
        .and_then(toml::Value::as_integer)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InjectStrategy, ProviderKind, SpellbookEntry, VoiceName, VoiceProvider};

    #[test]
    fn loading_a_v1_file_backs_it_up_and_rewrites_it_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let original = "version = 1\n[spellbook]\nterms = [\"Eldrazi\"]\n";
        std::fs::write(&path, original).expect("seed v1 config");

        let s = Settings::load(&path).expect("loads");
        assert_eq!(s.spellbook.terms(), vec!["Eldrazi"]);

        // The backup is version-stamped and holds the file exactly as it was:
        // that is what makes a bad mapping recoverable.
        let backup = dir.path().join("config.toml.v1.bak");
        assert_eq!(
            std::fs::read_to_string(&backup).expect("backup written"),
            original
        );

        // The file itself is rewritten in the new shape, so the migration runs
        // once rather than on every launch.
        let migrated = std::fs::read_to_string(&path).expect("config still readable");
        assert!(migrated.contains("[[spellbook.entries]]"), "{migrated}");
        assert!(
            migrated.contains(&format!("version = {CONFIG_VERSION}")),
            "{migrated}"
        );

        // A second load is a no-op: no v2 backup appears.
        Settings::load(&path).expect("loads again");
        assert!(
            !dir.path().join("config.toml.v2.bak").exists(),
            "an already-current file must not be migrated again"
        );
    }

    #[test]
    fn a_current_file_is_never_touched_on_load() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let current = Settings::default();
        current.save(&path).expect("save");
        let before = std::fs::read_to_string(&path).expect("read");

        Settings::load(&path).expect("loads");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert!(!dir.path().join("config.toml.v1.bak").exists());
        assert!(!dir.path().join("config.toml.v2.bak").exists());
    }

    #[test]
    fn an_unstamped_file_is_treated_as_pre_v1_and_migrated() {
        // Files predating the version stamp deserialize to the current value,
        // so the stamp has to be read from the raw text or the migration is
        // invisible.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[spellbook]\nterms = [\"Eldrazi\"]\n").expect("seed");

        Settings::load(&path).expect("loads");
        assert!(
            dir.path().join("config.toml.v0.bak").exists(),
            "an unstamped file must still be backed up before rewriting"
        );
    }

    #[test]
    fn unknown_keys_are_tolerated() {
        let s = Settings::from_toml(
            r#"
            future_top_level = "ignored"

            [provider]
            kind = "openai"
            future_key = 42

            [some_future_section]
            x = 1
            "#,
        )
        .expect("unknown keys must not fail the parse");
        assert_eq!(s.provider.kind, ProviderKind::Openai);
        assert_eq!(s.provider.resolved_model(), "gpt-transcribe");
    }

    #[test]
    fn malformed_toml_is_a_parse_error() {
        let err = Settings::from_toml("[provider\nkind=").expect_err("bad TOML must fail");
        assert!(matches!(err, ConfigError::Parse(_)));
    }

    #[test]
    fn missing_file_loads_defaults() {
        let s = Settings::load(Path::new("Z:/definitely/not/here/config.toml"))
            .expect("missing file falls back to defaults");
        assert_eq!(s.provider.kind, ProviderKind::Deepgram);
    }

    #[test]
    fn version_defaults_to_current_and_explicit_value_parses() {
        let s = Settings::from_toml("").expect("empty TOML parses");
        assert_eq!(s.version, CONFIG_VERSION);

        // An older stamp is migrated up: after `from_toml` the in-memory model
        // really is current-generation.
        let s = Settings::from_toml("version = 1").expect("explicit stamp parses");
        assert_eq!(s.version, CONFIG_VERSION);

        // A newer stamp is left alone. Two Hark versions sharing one config is
        // the case that matters: the older build must not relabel the file.
        let future = CONFIG_VERSION + 5;
        let s = Settings::from_toml(&format!("version = {future}")).expect("future stamp parses");
        assert_eq!(s.version, future, "a future schema stamp must survive");
    }

    #[test]
    fn to_toml_stamps_the_version_and_omits_none_fields() {
        let text = Settings::default().to_toml().expect("defaults serialize");
        assert!(
            text.contains(&format!("version = {CONFIG_VERSION}")),
            "saved files are self-describing: {text}"
        );
        assert!(
            !text.contains("base_url"),
            "unset options must not serialize as nulls or empties: {text}"
        );
        // What we write must load back.
        Settings::from_toml(&text).expect("serialized defaults re-parse");
    }

    #[test]
    fn save_then_load_round_trips_non_default_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("config.toml");

        let mut s = Settings::default();
        s.provider.kind = ProviderKind::Openai;
        s.provider.model = Some("whisper-1".to_string());
        s.provider.live = true;
        s.hotkey.ptt_key = "RCtrl".to_string();
        s.spellbook.entries = vec![SpellbookEntry::new("Hark"), SpellbookEntry::new("Modero")];
        s.history.capture = false;
        s.history.max_entries = 250;
        s.general.always_on_top = true;
        s.general.exit_on_close = true;
        s.voice.default = VoiceName::Professional;
        s.voice.provider = Some(VoiceProvider {
            kind: ProviderKind::Openai,
            base_url: None,
            model: Some("gpt-5-nano".to_string()),
            temperature: None,
            reasoning_effort: Some("minimal".to_string()),
            key_account: None,
        });

        s.save(&path).expect("save creates parent dirs and writes");
        assert!(
            !path.with_extension("toml.tmp").exists(),
            "temp file is renamed away"
        );

        let loaded = Settings::load(&path).expect("saved file loads");
        assert_eq!(loaded.version, CONFIG_VERSION);
        assert_eq!(loaded.provider.kind, ProviderKind::Openai);
        assert_eq!(loaded.provider.model.as_deref(), Some("whisper-1"));
        assert!(loaded.provider.live);
        assert_eq!(loaded.provider.base_url, None);
        assert_eq!(loaded.hotkey.ptt_key, "RCtrl");
        assert_eq!(loaded.spellbook.terms(), vec!["Hark", "Modero"]);
        assert!(!loaded.history.capture);
        assert_eq!(loaded.history.max_entries, 250);
        assert!(loaded.general.always_on_top);
        assert!(loaded.general.exit_on_close);
        assert_eq!(loaded.voice.default, VoiceName::Professional);
        let p = loaded.voice.provider.expect("provider table round-trips");
        assert_eq!(p.kind, ProviderKind::Openai);
        assert_eq!(p.model.as_deref(), Some("gpt-5-nano"));
        assert_eq!(p.temperature, None);
        assert_eq!(p.reasoning_effort.as_deref(), Some("minimal"));

        // Untouched sections keep their defaults through the round trip.
        assert_eq!(loaded.audio.preroll_ms, 300);
        assert_eq!(loaded.inject.strategy, InjectStrategy::Clipboard);
    }

    #[test]
    fn saving_over_an_existing_file_replaces_it() {
        // The UI saves repeatedly over the same path; the rename step must
        // replace the existing config on Windows as well as Unix.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");

        let mut s = Settings::default();
        s.hotkey.ptt_key = "RCtrl".to_string();
        s.save(&path).expect("first save");

        s.hotkey.ptt_key = "LAlt".to_string();
        s.save(&path).expect("second save over the existing file");

        let loaded = Settings::load(&path).expect("loads");
        assert_eq!(loaded.hotkey.ptt_key, "LAlt");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn saving_after_a_failed_load_keeps_the_original_bytes_and_prior_backups() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let prior = dir.path().join("config.toml.invalid.bak");
        std::fs::write(&prior, b"previous recovery").unwrap();
        let original = b"# hand-edited\r\n[provider]\r\nkind = 'unknown'\r\n";
        std::fs::write(&path, original).unwrap();

        assert!(Settings::load_with_migrations(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let mut draft = Settings::default();
        draft.voice.default = VoiceName::Professional;
        draft.save(&path).unwrap();

        assert_eq!(std::fs::read(prior).unwrap(), b"previous recovery");
        assert_eq!(
            std::fs::read(dir.path().join("config.toml.invalid.1.bak"))
                .expect("the failed load must remain recoverable"),
            original
        );
        assert_eq!(Settings::load(&path).unwrap(), draft);
    }

    #[test]
    fn save_rechecks_for_invalid_edits_even_after_a_successful_load() {
        for original in [
            b"[provider\nkind = ".as_slice(),
            b"[history]\nmax_entries = 0\n",
            b"\xff\xfe\x00\x80",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            Settings::default().save(&path).unwrap();
            let settings = Settings::load(&path).unwrap();
            fs::write(&path, original).unwrap();
            settings.save(&path).unwrap();
            assert_eq!(
                fs::read(path.with_added_extension("invalid.bak")).unwrap(),
                original
            );
            assert_eq!(Settings::load(&path).unwrap(), settings);
        }
    }

    #[test]
    fn read_failure_blocks_saving_and_recovery_still_backs_up_the_first_readable_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::create_dir(&path).unwrap();
        assert!(matches!(Settings::load(&path), Err(ConfigError::Io { .. })));
        let settings = Settings::default();
        assert!(matches!(settings.save(&path), Err(ConfigError::Io { .. })));
        assert!(path.is_dir());
        fs::remove_dir(&path).unwrap();
        let recovered = format!("version = {CONFIG_VERSION}\n[history]\ncapture = false\n");
        fs::write(&path, &recovered).unwrap();
        settings.save(&path).unwrap();
        settings.save(&path).unwrap();
        assert_eq!(
            fs::read_to_string(path.with_added_extension("invalid.bak")).unwrap(),
            recovered
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn failed_backup_leaves_original_in_place_and_does_not_disclose_its_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = b"[provider]\nkind = 'private-marker'\n";
        fs::write(&path, original).unwrap();
        fs::create_dir(path.with_added_extension("invalid.bak")).unwrap();
        let err = Settings::default().save(&path).unwrap_err();
        assert!(matches!(err, ConfigError::Write { .. }));
        assert!(err.to_string().contains("backup failed"));
        assert!(!err.to_string().contains("private-marker"));
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn startup_errors_point_to_the_bad_line_without_quoting_the_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[provider]\nkind = 'private-marker'\n").unwrap();
        let error = Settings::load(&path).unwrap_err();
        assert!(error.to_string().contains("line 2"));
        assert!(!format!("{error} {error:?}").contains("private-marker"));
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_symlink_is_not_a_missing_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::os::unix::fs::symlink(dir.path().join("missing"), &path).unwrap();
        assert!(Settings::load(&path).is_err());
        assert!(Settings::default().save(&path).is_err());
        assert!(path.is_symlink());
    }

    #[test]
    fn concurrent_saves_leave_one_recovery_copy_and_a_complete_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = b"[invalid";
        fs::write(&path, original).unwrap();
        let stale = path.with_added_extension("tmp");
        fs::write(&stale, b"unrelated temp file").unwrap();
        let mut first = Settings::default();
        first.history.capture = false;
        let mut second = Settings::default();
        second.hotkey.ptt_key = "RCtrl".into();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for settings in [&first, &second] {
                let (barrier, path) = (&barrier, &path);
                scope.spawn(move || {
                    barrier.wait();
                    settings.save(path).unwrap();
                });
            }
        });
        let saved = Settings::load(&path).unwrap();
        assert!(saved == first || saved == second);
        assert_eq!(
            fs::read(path.with_added_extension("invalid.bak")).unwrap(),
            original
        );
        assert_eq!(fs::read(stale).unwrap(), b"unrelated temp file");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
    }

    #[test]
    fn migration_never_replaces_a_previous_backup_of_the_same_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let prior = path.with_added_extension("v1.bak");
        fs::write(&prior, "earlier backup").unwrap();
        fs::write(&path, "version = 1").unwrap();
        Settings::load(&path).unwrap();
        assert_eq!(fs::read_to_string(prior).unwrap(), "earlier backup");
        assert_eq!(
            fs::read_to_string(path.with_added_extension("v1.1.bak")).unwrap(),
            "version = 1"
        );
        assert_eq!(
            Settings::version_of(&fs::read_to_string(path).unwrap()),
            CONFIG_VERSION
        );
    }

    #[test]
    fn save_after_an_in_memory_migration_still_requires_the_versioned_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let blocked = path.with_added_extension("v1.bak");
        fs::create_dir(&blocked).unwrap();
        fs::write(&path, "version = 1").unwrap();
        let migrated = Settings::load(&path).unwrap();
        assert_eq!(migrated.version, CONFIG_VERSION);
        assert!(matches!(
            migrated.save(&path),
            Err(ConfigError::Write { .. })
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "version = 1");
        fs::remove_dir(&blocked).unwrap();
        migrated.save(&path).unwrap();
        assert_eq!(fs::read_to_string(blocked).unwrap(), "version = 1");
        assert_eq!(Settings::load(&path).unwrap(), migrated);
    }

    #[test]
    fn save_validates_before_writing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");

        let mut s = Settings::default();
        s.history.max_entries = 0;
        let err = s.save(&path).expect_err("invalid settings must not save");
        assert!(matches!(err, ConfigError::Invalid(_)));
        assert!(!path.exists(), "nothing may be written on a failed save");
    }
}
