//! The cancellable searches: the same answers as `entries`, `entry_count` and
//! `meetings`, no second scan when the first one already counted, and a stop
//! at the next row once cancelled.

use hark_crypto::aead::KeyRing;
use hark_crypto::MasterKey;
use hark_store::{MeetingSegment, NewDictation, NewMeeting, Store, StoreError};
use std::cell::Cell;

fn ring() -> KeyRing {
    KeyRing::from_master_keys(&MasterKey::generate().unwrap(), &[]).unwrap()
}

fn dictation(ts_ms: i64, raw: &str, final_text: &str) -> NewDictation {
    NewDictation {
        ts_ms,
        raw_text: raw.to_string(),
        final_text: final_text.to_string(),
        voice: "clean".to_string(),
        stt_provider: "deepgram".to_string(),
        stt_model: "nova-3".to_string(),
        cleanup_model: None,
        invocation: None,
        audio_ms: 1_000,
        stt_ms: 200,
        cleanup_ms: None,
        total_ms: 300,
        spellbook_replacements: None,
        foreground_app: None,
        delivered: true,
    }
}

fn fill(store: &mut Store) {
    let texts = [
        ("the budget is LATE", "The budget is late."),
        ("100% sure_thing", "100% sure_thing!"),
        ("çelik ÉCLAIR", "Çelik éclair"),
        ("only raw here", "something else"),
        ("quarterly review", "Quarterly Budget review"),
    ];
    // Shared timestamps, so the id tie-break is exercised too.
    for i in 0..60 {
        let (raw, fin) = texts[i % texts.len()];
        store
            .record(&dictation(1_000 + (i / 3) as i64, raw, fin), true)
            .unwrap();
    }
    for (i, text) in texts.iter().enumerate() {
        let id = format!("m{i}");
        store
            .create_meeting(&NewMeeting {
                id: id.clone(),
                started_ms: i as i64,
                trigger: "manual".to_string(),
                app_hint: None,
                stt_provider: "deepgram".to_string(),
            })
            .unwrap();
        store.set_meeting_title(&id, text.1).unwrap();
        for text in [text.0, "filler words", "another line"] {
            let line = MeetingSegment {
                start_ms: 0,
                end_ms: 1,
                channel: 0,
                speaker: None,
                text: text.to_string(),
            };
            store.append_meeting_segment(&id, &line).unwrap();
        }
    }
}

#[test]
fn searches_answer_exactly_like_the_queries_they_stand_in_for() {
    let mut encrypted = Store::open_in_memory_encrypted(&ring()).unwrap();
    let mut plain = Store::open_in_memory().unwrap();
    for store in [&mut encrypted, &mut plain] {
        fill(store);
        for query in [
            "budget",
            "BuDgEt",
            " budget is ",
            "review budget",
            "100%",
            "_",
            "\\",
            "late.",
            "éclair",
            "\"budget\" AND (",
            "*",
            "zz",
            "e",
        ] {
            // 12, 24 and 60 rows match some of these: below, at and above.
            for limit in [1, 11, 12, 13, 24, 60, 100] {
                let got = store.search_entries(query, limit, &|| false).unwrap();
                let want = store.entries(Some(query), limit, 0).unwrap();
                let key = |e: &hark_store::Entry| (e.id, e.raw_text.clone(), e.final_text.clone());
                assert!(
                    got.entries.iter().map(key).eq(want.iter().map(key)),
                    "{query:?}"
                );
                assert_eq!(
                    got.matching,
                    store.entry_count(Some(query)).unwrap(),
                    "{query:?}"
                );
                assert_eq!(got.total, 60);
            }
            let got = store.search_meetings(query, &|| false).unwrap();
            let want = store.meetings(Some(query)).unwrap();
            assert!(
                got.iter().map(|m| &m.id).eq(want.iter().map(|m| &m.id)),
                "{query:?}"
            );
        }
    }
}

#[test]
fn a_page_that_holds_every_match_is_not_scanned_for_twice() {
    let mut store = Store::open_in_memory_encrypted(&ring()).unwrap();
    fill(&mut store);
    let rows = |query: &str, limit| {
        let seen = Cell::new(0);
        store
            .search_entries(query, limit, &|| {
                seen.set(seen.get() + 1);
                false
            })
            .unwrap();
        seen.get()
    };
    assert_eq!(rows("zz", 100), 60);
    assert_eq!(rows("only raw", 13), 60);
    // Exactly full: there may be more, so it has to count.
    assert!(rows("only raw", 12) > 60);
}

#[test]
fn a_cancelled_search_stops_at_the_next_row() {
    let mut store = Store::open_in_memory_encrypted(&ring()).unwrap();
    fill(&mut store);
    let asked = Cell::new(0);
    let after_five = || {
        asked.set(asked.get() + 1);
        asked.get() > 5
    };
    let result = store.search_entries("zz", 100, &after_five);
    assert!(matches!(result, Err(StoreError::Cancelled)));
    assert_eq!(asked.get(), 6);

    asked.set(0);
    let result = store.search_meetings("zz", &after_five);
    assert!(matches!(result, Err(StoreError::Cancelled)));
    assert_eq!(asked.get(), 6);

    // The connection is left usable, with no transaction open.
    store.record(&dictation(1, "zz", "zz"), true).unwrap();
    assert_eq!(
        store.search_entries("zz", 9, &|| false).unwrap().matching,
        1
    );
}

#[test]
fn a_tampered_row_fails_a_search_that_does_not_match_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hark.db");
    let mut store = Store::open_encrypted(&path, &ring()).unwrap();
    fill(&mut store);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE entries SET final_text = raw_text WHERE id = 1", [])
        .unwrap();
    assert!(matches!(
        store.search_entries("zz", 100, &|| false),
        Err(StoreError::Crypto(_))
    ));
}

#[test]
fn a_reused_id_is_not_the_deleted_entry() {
    let mut store = Store::open_in_memory().unwrap();
    store.record(&dictation(10, "old", "old"), true).unwrap();
    let id = store.entries(None, 1, 0).unwrap()[0].id;
    assert!(store.entry_exists(id, 10).unwrap());
    store.delete_entry(id).unwrap();
    assert!(!store.entry_exists(id, 10).unwrap());
    store.record(&dictation(20, "new", "new"), true).unwrap();
    assert_eq!(
        store.entries(None, 1, 0).unwrap()[0].id,
        id,
        "SQLite reused it"
    );
    assert!(!store.entry_exists(id, 10).unwrap());
    assert!(!store.meeting_exists("m").unwrap());
}
