//! Integration tests for 256-bit AES-256-GCM encryption at rest in `hark-store`:
//! legacy plaintext migration with zero plaintext residue, fail-closed wrong-key
//! and unkeyed open guards, ciphertext tampering and column-swap rejection,
//! encrypted search & voice pattern analysis, and dual-read key rotation.

use hark_crypto::aead::KeyRing;
use hark_crypto::MasterKey;
use hark_store::{
    InsightsRequest, MeetingSegment, NameSource, NewDictation, NewMeeting, SpeakerName, Store,
    StoreError,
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
}
