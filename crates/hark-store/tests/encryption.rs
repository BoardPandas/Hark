//! Integration tests for 256-bit AES-256-GCM encryption at rest in `hark-store`:
//! legacy plaintext migration with zero plaintext residue, fail-closed wrong-key
//! and unkeyed open guards, ciphertext tampering and column-swap rejection,
//! encrypted search & voice pattern analysis, and dual-read key rotation.

use hark_crypto::aead::KeyRing;
use hark_crypto::MasterKey;
use hark_store::{
    InsightsRequest, MeetingSegment, NameSource, NewDictation, NewMeeting, NewSuggestion,
    SpeakerName, Store, StoreError,
};

fn ring() -> KeyRing {
    let m = MasterKey::generate().unwrap();
    KeyRing::from_master_keys(&m, &[]).unwrap()
}

fn dictation(ts_ms: i64, raw: &str, final_text: &str, invocation: Option<&str>) -> NewDictation {
    NewDictation {
        ts_ms,
        raw_text: raw.to_string(),
        final_text: final_text.to_string(),
        voice: "direct".to_string(),
        stt_provider: "deepgram".to_string(),
        stt_model: "nova-3".to_string(),
        cleanup_model: None,
        invocation: invocation.map(str::to_string),
        audio_ms: 1_000,
        stt_ms: 200,
        cleanup_ms: None,
        total_ms: 300,
        spellbook_replacements: Some(0),
        foreground_app: None,
        delivered: true,
    }
}

fn meeting(id: &str, started_ms: i64) -> NewMeeting {
    NewMeeting {
        id: id.to_string(),
        started_ms,
        trigger: "manual".to_string(),
        app_hint: Some("zoom".to_string()),
        stt_provider: "deepgram".to_string(),
    }
}

fn segment(text: &str) -> MeetingSegment {
    MeetingSegment {
        start_ms: 0,
        end_ms: 1_000,
        channel: 1,
        speaker: Some(0),
        text: text.to_string(),
    }
}

#[test]
fn encrypted_segment_search_folds_latin_accents_in_queries_and_transcripts() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open_encrypted(&dir.path().join("search.db"), &ring()).unwrap();
    store.create_meeting(&meeting("m1", 1)).unwrap();
    store
        .append_meeting_segment(
            "m1",
            &segment("José sent the re\u{301}sume\u{301} from Montreal. Йод."),
        )
        .unwrap();
    for query in ["jose", "RESUME", "résumé", "Montréal", "Jose\u{301}", "йод"] {
        assert_eq!(store.meetings(Some(query)).unwrap().len(), 1, "{query}");
    }
    for query in ["resum", "sume", "иод"] {
        assert!(store.meetings(Some(query)).unwrap().is_empty(), "{query}");
    }
}

#[test]
fn legacy_plaintext_db_migrates_to_encrypted_with_zero_plaintext_residue() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");

    const SECRET_RAW: &str = "QUANTUM_SENTINEL_RAW_DICTATION_991";
    const SECRET_FINAL: &str = "QUANTUM_SENTINEL_FINAL_DICTATION_992";
    const SECRET_INV: &str = "QUANTUM_SENTINEL_INVOCATION_993";
    const SECRET_TITLE: &str = "QUANTUM_SENTINEL_MEETING_TITLE_994";
    const SECRET_NOTES: &str = r#"{"summary":"QUANTUM_SENTINEL_NOTES_995"}"#;
    const SECRET_SEG: &str = "discuss QUANTUM_SENTINEL_SEGMENT_996 rollout";
    const SECRET_SPEAKER: &str = "QUANTUM_SENTINEL_SPEAKER_997";

    // Build a legacy plaintext database with entries, meetings, segments (and
    // FTS5), notes, speaker names, and frozen 004 meeting_speakers rows.
    {
        let mut plain = Store::open(&db_path).unwrap();
        plain
            .record(
                &dictation(1_000, SECRET_RAW, SECRET_FINAL, Some(SECRET_INV)),
                true,
            )
            .unwrap();
        plain.create_meeting(&meeting("m1", 2_000)).unwrap();
        plain.set_meeting_title("m1", SECRET_TITLE).unwrap();
        plain.set_meeting_notes("m1", Some(SECRET_NOTES)).unwrap();
        plain
            .append_meeting_segment("m1", &segment(SECRET_SEG))
            .unwrap();
        plain
            .set_speaker_name("m1", "them:0", SECRET_SPEAKER)
            .unwrap();
        drop(plain);

        // Also seed a legacy row in frozen 004 `meeting_speakers`.
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "INSERT INTO meeting_speakers (meeting_id, speaker, display_name) \
             VALUES ('m1', 0, ?1)",
            rusqlite::params![SECRET_SPEAKER],
        )
        .unwrap();
    }

    // Reopen with encryption: migrates all rows, drops FTS5 & meeting_speakers,
    // and VACUUMs freed pages + truncates WAL.
    let key = ring();
    {
        let store = Store::open_encrypted(&db_path, &key).unwrap();
        let entries = store.entries(None, 10, 0).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].raw_text, SECRET_RAW);
        assert_eq!(entries[0].final_text, SECRET_FINAL);
        assert_eq!(entries[0].invocation.as_deref(), Some(SECRET_INV));

        let detail = store.meeting("m1").unwrap().unwrap();
        assert_eq!(detail.summary.title.as_deref(), Some(SECRET_TITLE));
        assert_eq!(detail.notes_json.as_deref(), Some(SECRET_NOTES));
        assert_eq!(detail.segments[0].text, SECRET_SEG);
        assert_eq!(detail.speakers[0].display_name, SECRET_SPEAKER);

        // Search works over encrypted entries and meetings.
        assert_eq!(
            store.entries(Some("sentinel_final"), 10, 0).unwrap().len(),
            1
        );
        assert_eq!(store.entry_count(Some("sentinel_raw")).unwrap(), 1);
        assert_eq!(
            store
                .meetings(Some("quantum_sentinel_segment_996"))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(store.meetings(Some("meeting_title_994")).unwrap().len(), 1);
        assert!(store.meetings(Some("nonexistent")).unwrap().is_empty());

        // Insights voice pattern analysis decrypts sampled entries cleanly.
        let insights = store
            .insights(&InsightsRequest {
                days: 30,
                now_ms: 10_000,
                time_zone: jiff::tz::TimeZone::UTC,
                analyze_text: true,
            })
            .unwrap();
        assert!(insights.patterns.is_some());
    }

    // Scan raw disk bytes of hark.db and any WAL/SHM sidecars: ZERO plaintext!
    for suffix in ["", "-wal", "-shm"] {
        let p = dir.path().join(format!("hark.db{suffix}"));
        if !p.exists() {
            continue;
        }
        let raw = std::fs::read(&p).unwrap();
        for secret in [
            SECRET_RAW,
            SECRET_FINAL,
            SECRET_INV,
            SECRET_TITLE,
            SECRET_NOTES,
            SECRET_SEG,
            SECRET_SPEAKER,
        ] {
            assert!(
                !raw.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "plaintext sentinel {secret} leaked in {}",
                p.display()
            );
        }
    }
}

#[test]
fn encrypted_db_fails_closed_on_missing_or_wrong_key() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let k1 = ring();
    let k2 = ring();

    {
        let mut store = Store::open_encrypted(&db_path, &k1).unwrap();
        store
            .record(&dictation(1_000, "hello", "hello", None), true)
            .unwrap();
    }

    assert!(matches!(
        Store::open(&db_path),
        Err(StoreError::EncryptedWithoutKey)
    ));
    assert!(matches!(
        Store::open_encrypted(&db_path, &k2),
        Err(StoreError::Crypto(_))
    ));
}

#[test]
fn ciphertext_tampering_and_column_swapping_are_detected() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let key = ring();

    {
        let mut store = Store::open_encrypted(&db_path, &key).unwrap();
        store
            .record(&dictation(1_000, "raw words", "final words", None), true)
            .unwrap();
    }

    // Swap encrypted raw_text into final_text column: AAD mismatch must fail.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute("UPDATE entries SET final_text = raw_text", [])
            .unwrap();
    }
    let store = Store::open_encrypted(&db_path, &key).unwrap();
    assert!(matches!(
        store.entries(None, 10, 0),
        Err(StoreError::Crypto(_))
    ));
}

#[test]
fn corrupt_meeting_notes_are_present_in_the_list_and_rejected_in_detail() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let mut store = Store::open_encrypted(&db_path, &ring()).unwrap();
    store.create_meeting(&meeting("m1", 1_000)).unwrap();
    let conn = rusqlite::Connection::open(&db_path).unwrap();

    conn.execute(
        "UPDATE meetings SET notes_json = 'hark:enc:v1:invalid' WHERE id = 'm1'",
        [],
    )
    .unwrap();
    assert!(store.meetings(None).unwrap()[0].has_notes);
    assert!(matches!(store.meeting("m1"), Err(StoreError::Crypto(_))));

    conn.execute("UPDATE meetings SET notes_json = X'FF' WHERE id = 'm1'", [])
        .unwrap();
    assert!(store.meetings(None).unwrap()[0].has_notes);
    assert!(matches!(store.meeting("m1"), Err(StoreError::Db(_))));
}

#[test]
fn dual_read_key_rotation_re_encrypts_rows_under_new_primary_key() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let old_master = MasterKey::generate().unwrap();
    let new_master = MasterKey::generate().unwrap();
    let old_ring = KeyRing::from_master_keys(&old_master, &[]).unwrap();

    {
        let mut store = Store::open_encrypted(&db_path, &old_ring).unwrap();
        store
            .record(
                &dictation(1_000, "before rotation", "before rotation", None),
                true,
            )
            .unwrap();
        store.create_meeting(&meeting("m1", 2_000)).unwrap();
        store.set_meeting_title("m1", "Board Review").unwrap();
        store
            .append_meeting_segment("m1", &segment("rotate everything cleanly"))
            .unwrap();
        store
            .apply_speaker_names(
                "m1",
                &[SpeakerName {
                    key: "them:0".into(),
                    display_name: "Alice".into(),
                    source: NameSource::User,
                    evidence_ms: None,
                }],
            )
            .unwrap();
        let suggestion = NewSuggestion {
            heard: "Al Drazi".into(),
            term: "Eldrazi".into(),
            seen: 1,
        };
        store.save_suggestions(&[suggestion], 1_000, 1_000).unwrap();
    }

    // Open once with [new, old] -> re-encrypts everything under new_master.
    {
        let rotation_ring = KeyRing::from_master_keys(&new_master, &[old_master]).unwrap();
        let store = Store::open_encrypted(&db_path, &rotation_ring).unwrap();
        assert_eq!(
            store.entries(None, 10, 0).unwrap()[0].final_text,
            "before rotation"
        );
        assert_eq!(
            store.meeting("m1").unwrap().unwrap().speakers[0].display_name,
            "Alice"
        );
    }

    // Now open with ONLY new_master (old key retired) -> succeeds!
    let new_only = KeyRing::from_master_keys(&new_master, &[]).unwrap();
    let store = Store::open_encrypted(&db_path, &new_only).unwrap();
    assert_eq!(
        store.entries(None, 10, 0).unwrap()[0].final_text,
        "before rotation"
    );
    let detail = store.meeting("m1").unwrap().unwrap();
    assert_eq!(detail.summary.title.as_deref(), Some("Board Review"));
    assert_eq!(detail.segments[0].text, "rotate everything cleanly");
    assert_eq!(detail.speakers[0].display_name, "Alice");
    let suggestion = &store.pending_suggestions().unwrap()[0];
    assert_eq!(
        (suggestion.heard.as_str(), suggestion.term.as_str()),
        ("Al Drazi", "Eldrazi")
    );
}

#[test]
fn stray_plaintext_rows_written_by_older_build_are_encrypted_on_reopen_without_residue() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let key = ring();

    const STRAY_RAW: &str = "STRAY_OLDER_BUILD_RAW_401";
    const STRAY_FINAL: &str = "STRAY_OLDER_BUILD_FINAL_402";
    const STRAY_INV: &str = "STRAY_OLDER_BUILD_INV_403";
    const STRAY_TITLE: &str = "STRAY_OLDER_BUILD_TITLE_404";
    const STRAY_NOTES: &str = r#"{"summary":"STRAY_OLDER_BUILD_NOTES_405"}"#;
    const STRAY_SEG: &str = "STRAY_OLDER_BUILD_SEGMENT_406";
    const STRAY_SPEAKER: &str = "STRAY_OLDER_BUILD_SPEAKER_407";
    const STRAY_LEGACY_SPEAKER: &str = "STRAY_OLDER_BUILD_FROZEN_SPEAKER_408";

    {
        let mut store = Store::open_encrypted(&db_path, &key).unwrap();
        store
            .record(&dictation(1_000, "enc before", "enc before", None), true)
            .unwrap();
        store.create_meeting(&meeting("m-enc", 1_500)).unwrap();
        store
            .set_meeting_title("m-enc", "Already encrypted title")
            .unwrap();
    }

    // Simulate a pre-0.73 build opening the already-encrypted user_version=9 DB
    // and inserting plaintext rows (including short strings, an empty string,
    // a row sandwiched before a newer encrypted row, and partial plaintext
    // columns on an already-encrypted meeting row).
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "INSERT INTO entries (ts_ms, raw_text, final_text, voice, stt_provider, \
             stt_model, cleanup_model, invocation, stt_ms, cleanup_ms, total_ms, delivered) \
             VALUES (2000, ?1, ?2, 'direct', 'gemini', 'gemini-3.5-transcribe-live', \
                     NULL, ?3, 100, NULL, 200, 1)",
            rusqlite::params![STRAY_RAW, STRAY_FINAL, STRAY_INV],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO entries (ts_ms, raw_text, final_text, voice, stt_provider, \
             stt_model, cleanup_model, invocation, stt_ms, cleanup_ms, total_ms, delivered) \
             VALUES (2500, 'ok', '', 'direct', 'gemini', 'gemini-3.5-transcribe-live', \
                     NULL, NULL, 100, NULL, 200, 1)",
            [],
        )
        .unwrap();
        // Partial plaintext on an existing encrypted meeting (title encrypted, notes plaintext).
        conn.execute(
            "UPDATE meetings SET notes_json = ?1 WHERE id = 'm-enc'",
            rusqlite::params![STRAY_NOTES],
        )
        .unwrap();
        // Full plaintext meeting + segment + speaker name + frozen meeting_speakers row.
        conn.execute(
            "INSERT INTO meetings (id, started_ms, trigger, stt_provider, title) \
             VALUES ('m-plain', 2600, 'manual', 'deepgram', ?1)",
            rusqlite::params![STRAY_TITLE],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO meeting_segments (meeting_id, start_ms, end_ms, channel, speaker, text) \
             VALUES ('m-plain', 0, 1000, 1, 0, ?1)",
            rusqlite::params![STRAY_SEG],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO meeting_speaker_names (meeting_id, speaker_key, display_name, source) \
             VALUES ('m-plain', 'them:0', ?1, 'user')",
            rusqlite::params![STRAY_SPEAKER],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO meeting_speakers (meeting_id, speaker, display_name) \
             VALUES ('m-plain', 0, ?1)",
            rusqlite::params![STRAY_LEGACY_SPEAKER],
        )
        .unwrap();
    }

    // Wrong key MUST still fail closed before healing runs.
    let wrong_key = ring();
    assert!(matches!(
        Store::open_encrypted(&db_path, &wrong_key),
        Err(StoreError::Crypto(_))
    ));

    // Reopening with the real key heals all stray plaintext rows, preserves
    // already-encrypted rows without double-encrypting, and scrubs disk pages.
    {
        let mut store = Store::open_encrypted(&db_path, &key).unwrap();
        store
            .record(&dictation(3_000, "enc after", "enc after", None), true)
            .unwrap();
        let entries = store.entries(None, 10, 0).unwrap();
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].final_text, "enc after");
        assert_eq!(entries[1].raw_text, "ok");
        assert_eq!(entries[1].final_text, "");
        assert_eq!(entries[2].raw_text, STRAY_RAW);
        assert_eq!(entries[2].final_text, STRAY_FINAL);
        assert_eq!(entries[2].invocation.as_deref(), Some(STRAY_INV));
        assert_eq!(entries[3].final_text, "enc before");

        let partial = store.meeting("m-enc").unwrap().unwrap();
        assert_eq!(
            partial.summary.title.as_deref(),
            Some("Already encrypted title")
        );
        assert_eq!(partial.notes_json.as_deref(), Some(STRAY_NOTES));

        let plain = store.meeting("m-plain").unwrap().unwrap();
        assert_eq!(plain.summary.title.as_deref(), Some(STRAY_TITLE));
        assert_eq!(plain.segments[0].text, STRAY_SEG);
        assert_eq!(plain.speakers[0].display_name, STRAY_SPEAKER);
    }

    // Reopen again (clean fast path) and verify zero plaintext on disk.
    let store = Store::open_encrypted(&db_path, &key).unwrap();
    assert_eq!(store.entries(None, 10, 0).unwrap().len(), 4);
    drop(store);

    for suffix in ["", "-wal", "-shm"] {
        let p = dir.path().join(format!("hark.db{suffix}"));
        if !p.exists() {
            continue;
        }
        let raw = std::fs::read(&p).unwrap();
        for secret in [
            STRAY_RAW,
            STRAY_FINAL,
            STRAY_INV,
            STRAY_TITLE,
            STRAY_NOTES,
            STRAY_SEG,
            STRAY_SPEAKER,
            STRAY_LEGACY_SPEAKER,
        ] {
            assert!(
                !raw.windows(secret.len()).any(|w| w == secret.as_bytes()),
                "stray plaintext sentinel {secret} survived in {}",
                p.display()
            );
        }
    }
}

#[test]
fn corrupted_prefixed_ciphertext_is_not_overwritten_by_stray_plaintext_healing() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let key = ring();

    {
        let mut store = Store::open_encrypted(&db_path, &key).unwrap();
        store
            .record(&dictation(1_000, "raw", "final", None), true)
            .unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE entries SET final_text = 'hark:enc:v1:not-valid-base64!!!'",
            [],
        )
        .unwrap();
    }

    let store = Store::open_encrypted(&db_path, &key).unwrap();
    assert!(matches!(
        store.entries(None, 10, 0),
        Err(StoreError::Crypto(_))
    ));
}

#[test]
fn newer_schema_user_version_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let key = ring();

    {
        let _store = Store::open_encrypted(&db_path, &key).unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
    }

    assert!(matches!(
        Store::open_encrypted(&db_path, &key),
        Err(StoreError::UnsupportedSchemaVersion { found: 999, .. })
    ));
    assert!(matches!(
        Store::open(&db_path),
        Err(StoreError::UnsupportedSchemaVersion { found: 999, .. })
    ));
}

#[test]
fn stray_plaintext_healing_and_dual_read_rotation_compose_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let old_master = MasterKey::generate().unwrap();
    let new_master = MasterKey::generate().unwrap();
    let old_ring = KeyRing::from_master_keys(&old_master, &[]).unwrap();

    {
        let mut store = Store::open_encrypted(&db_path, &old_ring).unwrap();
        store
            .record(&dictation(1_000, "old key row", "old key row", None), true)
            .unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "INSERT INTO entries (ts_ms, raw_text, final_text, voice, stt_provider, \
             stt_model, cleanup_model, invocation, stt_ms, cleanup_ms, total_ms, delivered) \
             VALUES (2000, 'stray plain', 'stray plain', 'direct', 'deepgram', 'nova-3', \
                     NULL, NULL, 100, NULL, 200, 1)",
            [],
        )
        .unwrap();
    }

    // Open with [new, old]: heals stray plaintext under new key and rotates old row.
    {
        let rotation_ring = KeyRing::from_master_keys(&new_master, &[old_master]).unwrap();
        let store = Store::open_encrypted(&db_path, &rotation_ring).unwrap();
        let entries = store.entries(None, 10, 0).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].final_text, "stray plain");
        assert_eq!(entries[1].final_text, "old key row");
    }

    // Retired old key is no longer needed.
    let new_only = KeyRing::from_master_keys(&new_master, &[]).unwrap();
    let store = Store::open_encrypted(&db_path, &new_only).unwrap();
    let entries = store.entries(None, 10, 0).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].final_text, "stray plain");
    assert_eq!(entries[1].final_text, "old key row");
}

/// Names of the partial indexes behind the startup plaintext check.
fn plaintext_indexes(conn: &rusqlite::Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT name FROM sqlite_master \
             WHERE type = 'index' AND name GLOB 'idx_*_plaintext' ORDER BY name",
        )
        .unwrap();
    let names = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    names
}

const PLANT_ENTRY: &str = "INSERT INTO entries (ts_ms, raw_text, final_text, voice, \
     stt_provider, stt_model, stt_ms, total_ms) \
     VALUES (2000, 'PLANTED_RAW', 'PLANTED_FINAL', 'v', 'p', 'm', 1, 1)";

#[test]
fn plaintext_indexes_are_added_without_a_schema_version_older_builds_would_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let key = ring();
    drop(Store::open_encrypted(&db_path, &key).unwrap());

    // A database as 0.74.12 leaves it: same version, no plaintext indexes,
    // here with a plaintext row an even older build added.
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let names = plaintext_indexes(&conn);
    assert_eq!(names.len(), 5);
    for name in &names {
        conn.execute_batch(&format!("DROP INDEX {name}")).unwrap();
    }
    conn.execute(PLANT_ENTRY, []).unwrap();

    let store = Store::open_encrypted(&db_path, &key).unwrap();
    assert_eq!(
        store.entries(None, 1, 0).unwrap()[0].raw_text,
        "PLANTED_RAW"
    );
    assert_eq!(plaintext_indexes(&conn), names);
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 10);
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
}

#[test]
fn a_blocked_index_build_never_skips_the_plaintext_check() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("hark.db");
    let key = ring();
    drop(Store::open_encrypted(&db_path, &key).unwrap());

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    for name in plaintext_indexes(&conn) {
        conn.execute_batch(&format!("DROP INDEX {name}")).unwrap();
    }
    conn.execute(PLANT_ENTRY, []).unwrap();

    // Another writer holds the lock, so neither the index build nor the repair
    // can run. The scan still finds the row, and the open fails rather than
    // carry on with plaintext in the database.
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(matches!(
        Store::open_encrypted(&db_path, &key),
        Err(StoreError::Db(_))
    ));
    assert!(plaintext_indexes(&conn).is_empty());
    conn.execute_batch("COMMIT").unwrap();

    let store = Store::open_encrypted(&db_path, &key).unwrap();
    assert_eq!(
        store.entries(None, 1, 0).unwrap()[0].raw_text,
        "PLANTED_RAW"
    );
    assert_eq!(plaintext_indexes(&conn).len(), 5);
    let stored: String = conn
        .query_row("SELECT raw_text FROM entries", [], |r| r.get(0))
        .unwrap();
    assert!(KeyRing::is_encrypted(&stored));
}
