//! Spellbook suggestions: what a check reads, and that an answer sticks.

use hark_crypto::aead::KeyRing;
use hark_crypto::MasterKey;
use hark_store::{NewDictation, NewSuggestion, Retention, Store, SuggestionStatus};

fn dictation(ts_ms: i64, raw: &str, invocation: Option<&str>) -> NewDictation {
    NewDictation {
        ts_ms,
        raw_text: raw.to_string(),
        final_text: format!("cleaned {raw}"),
        voice: "clean".to_string(),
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

fn pair(heard: &str, term: &str, seen: u32) -> NewSuggestion {
    NewSuggestion {
        heard: heard.into(),
        term: term.into(),
        seen,
    }
}

fn pending(store: &Store) -> Vec<(String, String, u32)> {
    store
        .pending_suggestions()
        .unwrap()
        .into_iter()
        .map(|s| (s.heard, s.term, s.seen))
        .collect()
}

/// Plain and encrypted, since production is always the latter.
fn stores() -> [Store; 2] {
    let ring = KeyRing::from_master_keys(&MasterKey::generate().unwrap(), &[]).unwrap();
    [
        Store::open_in_memory().unwrap(),
        Store::open_in_memory_encrypted(&ring).unwrap(),
    ]
}

#[test]
fn a_check_reads_the_providers_words_once_and_skips_invocations() {
    for mut store in stores() {
        assert!(store.read_dictations(10, 1_000).unwrap().is_none());
        assert_eq!(store.suggestions_checked_at().unwrap(), None);
        store.record(&dictation(1, "first", None), true).unwrap();
        store
            .record(&dictation(2, "my signature", Some("my signature")), true)
            .unwrap();
        store.record(&dictation(3, "second", None), true).unwrap();

        assert_eq!(store.unread_dictations().unwrap(), 2);
        let unread = store.read_dictations(10, 1_000).unwrap().unwrap();
        assert_eq!(unread.texts, ["second", "first"]);
        assert_eq!(unread.through_ms, 3);

        store.save_suggestions(&[], unread.through_ms, 50).unwrap();
        assert_eq!(store.suggestions_checked_at().unwrap(), Some(50));
        assert_eq!(store.unread_dictations().unwrap(), 0);
        assert!(store.read_dictations(10, 1_000).unwrap().is_none());

        store.record(&dictation(4, "third", None), true).unwrap();
        let unread = store.read_dictations(10, 1_000).unwrap().unwrap();
        assert_eq!(unread.texts, ["third"]);
    }
}

#[test]
fn a_check_is_bounded_by_entries_and_by_text_but_always_reads_one() {
    for mut store in stores() {
        for (ts, text) in [(1, "aaaa"), (2, "bbbb"), (3, "cccc")] {
            store.record(&dictation(ts, text, None), true).unwrap();
        }
        let read = |entries, chars| {
            let unread = store.read_dictations(entries, chars).unwrap().unwrap();
            assert_eq!(unread.through_ms, 3);
            unread.texts
        };
        assert_eq!(read(2, 1_000), ["cccc", "bbbb"]);
        assert_eq!(read(10, 9), ["cccc", "bbbb"]);
        assert_eq!(read(10, 1), ["cccc"]);
    }
}

#[test]
fn a_dismissed_pair_never_comes_back_and_an_undone_one_does() {
    for mut store in stores() {
        store
            .save_suggestions(&[pair("Al Drazi", "Eldrazi", 2)], 1, 1)
            .unwrap();
        let id = store.pending_suggestions().unwrap()[0].id;
        assert!(store
            .answer_suggestion(id, SuggestionStatus::Dismissed)
            .unwrap());
        store
            .save_suggestions(&[pair("al drazi", "ELDRAZI", 5)], 2, 2)
            .unwrap();
        assert!(pending(&store).is_empty());

        assert!(store
            .answer_suggestion(id, SuggestionStatus::Accepted)
            .unwrap());
        assert!(pending(&store).is_empty());
        assert!(store
            .answer_suggestion(id, SuggestionStatus::Pending)
            .unwrap());
        assert_eq!(pending(&store), [("Al Drazi".into(), "Eldrazi".into(), 7)]);
        assert!(!store
            .answer_suggestion(id + 1, SuggestionStatus::Accepted)
            .unwrap());
    }
}

#[test]
fn repeats_add_up_and_the_most_heard_comes_first() {
    for mut store in stores() {
        let found = [
            pair("madero", "Modero", 1),
            pair("Al Drazi", "Eldrazi", 2),
            pair("Madero", "modero", 1),
        ];
        store.save_suggestions(&found, 1, 1).unwrap();
        assert_eq!(
            pending(&store),
            [
                ("madero".into(), "Modero".into(), 2),
                ("Al Drazi".into(), "Eldrazi".into(), 2)
            ]
            .into_iter()
            .collect::<Vec<(String, String, u32)>>()
        );
        store
            .save_suggestions(&[pair("Al Drazi", "Eldrazi", 4)], 2, 2)
            .unwrap();
        assert_eq!(pending(&store)[0].2, 6);
        // A clock set back must not make an old check's dictations unread.
        store.save_suggestions(&[], 1, 3).unwrap();
        store
            .record(&dictation(2, "read already", None), true)
            .unwrap();
        assert_eq!(store.unread_dictations().unwrap(), 0);
    }
}

#[test]
fn clearing_history_removes_every_suggestion_and_retention_only_unanswered_ones() {
    const DAY: i64 = 86_400_000;
    for mut store in stores() {
        let found = [pair("madero", "Modero", 1), pair("Al Drazi", "Eldrazi", 2)];
        store.save_suggestions(&found, 1, DAY).unwrap();
        let first = store.pending_suggestions().unwrap()[0].id;
        store
            .answer_suggestion(first, SuggestionStatus::Dismissed)
            .unwrap();
        let keep = Retention {
            max_entries: 10,
            max_age_days: 7,
        };
        assert_eq!(store.prune(keep, 8 * DAY).unwrap(), 0);
        assert_eq!(pending(&store).len(), 1);
        assert_eq!(store.prune(keep, 9 * DAY).unwrap(), 1);
        store.save_suggestions(&found, 2, 9 * DAY).unwrap();
        assert_eq!(pending(&store), [("madero".into(), "Modero".into(), 1)]);

        assert_eq!(store.clear_entries().unwrap(), 2);
        store.save_suggestions(&found, 3, 9 * DAY).unwrap();
        assert_eq!(pending(&store).len(), 2);
    }
}
