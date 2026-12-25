//! Why an invocation cannot fire, worked out for the whole list at once.

use hark_config::Invocation;
use hark_spellbook::MIN_TRIGGER_WORDS;
use std::collections::HashSet;

/// Per entry, why it cannot fully arm, or `None` when its primary trigger
/// and every alternate are usable.
///
/// Mirrors `hark_spellbook::Expander::new`'s build-time gate, using the
/// spellbook's own tokenizer so the two can never disagree about what
/// counts as a word (hyphens split: "access-granted" is two words).
///
/// Whether a trigger is taken depends on every row above it, so call this
/// once per frame and index the result. Asking row by row is cubic.
pub(super) fn skip_reasons(entries: &[Invocation]) -> Vec<Option<&'static str>> {
    let mut seen = HashSet::new();
    entries
        .iter()
        .map(|entry| {
            let key = normalized(&entry.phrase);
            if word_count(&key) < MIN_TRIGGER_WORDS {
                return Some("Won't fire: a trigger needs at least two words.");
            }
            if entry.expansion.is_empty() {
                return Some("Won't fire: this invocation has no text to type.");
            }
            if !seen.insert(key) {
                return Some("Won't fire: an earlier invocation already uses this trigger.");
            }

            // The first bad alternate is the one reported, but the rest still
            // have to be claimed: they arm, so they shadow later rows.
            let mut reason = None;
            for alias in &entry.aliases {
                let key = normalized(alias);
                if word_count(&key) < MIN_TRIGGER_WORDS {
                    reason.get_or_insert(
                        "An alternate won't fire: each one needs at least two words.",
                    );
                } else if !seen.insert(key) {
                    reason.get_or_insert(
                        "An alternate won't fire: an earlier trigger or alternate already uses it.",
                    );
                }
            }
            reason
        })
        .collect()
}

fn normalized(phrase: &str) -> String {
    #[cfg(test)]
    tests::NORMALIZED.set(tests::NORMALIZED.get() + 1);
    hark_spellbook::normalized_phrase(phrase)
}

/// `phrase_word_count` of the phrase behind `key`, without tokenizing it
/// again: a key is its tokens joined by spaces, and no token holds one.
fn word_count(key: &str) -> usize {
    key.split_whitespace().count()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use hark_config::Scope;
    use std::cell::Cell;

    thread_local! {
        /// Phrases tokenized by `skip_reasons` on this thread.
        pub(crate) static NORMALIZED: Cell<usize> = const { Cell::new(0) };
    }

    fn entries(rows: &[(&str, &str)]) -> Vec<Invocation> {
        rows.iter()
            .map(|(phrase, expansion)| Invocation {
                phrase: phrase.to_string(),
                aliases: Vec::new(),
                expansion: expansion.to_string(),
                scope: Scope::Utterance,
            })
            .collect()
    }

    fn skip_reason(entries: &[Invocation], index: usize) -> Option<&'static str> {
        skip_reasons(entries)[index]
    }

    /// The per-row function `skip_reasons` replaced (0.74.12), kept verbatim
    /// as the oracle for the equality test.
    fn skip_reason_oracle(entries: &[Invocation], index: usize) -> Option<String> {
        let mut seen = Vec::new();
        for (row_index, entry) in entries.iter().enumerate().take(index + 1) {
            if hark_spellbook::phrase_word_count(&entry.phrase) < hark_spellbook::MIN_TRIGGER_WORDS
            {
                if row_index == index {
                    return Some("Won't fire: a trigger needs at least two words.".to_string());
                }
                continue;
            }
            if entry.expansion.is_empty() {
                if row_index == index {
                    return Some("Won't fire: this invocation has no text to type.".to_string());
                }
                continue;
            }

            let key = hark_spellbook::normalized_phrase(&entry.phrase);
            if seen.contains(&key) {
                if row_index == index {
                    return Some(
                        "Won't fire: an earlier invocation already uses this trigger.".to_string(),
                    );
                }
                continue;
            }
            seen.push(key);

            for alias in &entry.aliases {
                if hark_spellbook::phrase_word_count(alias) < hark_spellbook::MIN_TRIGGER_WORDS {
                    if row_index == index {
                        return Some(
                            "An alternate won't fire: each one needs at least two words."
                                .to_string(),
                        );
                    }
                    continue;
                }
                let key = hark_spellbook::normalized_phrase(alias);
                if seen.contains(&key) {
                    if row_index == index {
                        return Some(
                            "An alternate won't fire: an earlier trigger or alternate already uses it."
                                .to_string(),
                        );
                    }
                    continue;
                }
                seen.push(key);
            }
        }
        None
    }

    /// A small phrase pool, so lists collide often. Blank, short, mixed
    /// case, punctuated, hyphenated, and non-ASCII spellings.
    const DIRTY: &[&str] = &[
        "",
        "   ",
        "!!",
        "-",
        "granted",
        "Granted!",
        "access granted",
        "Access Granted",
        "ACCESS-GRANTED",
        "  access \t granted!  ",
        "access, granted.",
        "access granted now",
        "come in and",
        "Come-in and",
        "sign off",
        "sign\u{a0}off",
        "sign \u{2014} off",
        "sign.off",
        "\u{c9}t\u{e9} fini",
        "\u{e9}t\u{e9} FINI",
        "\u{130}stanbul ofisi",
        "don't stop",
        "7 8",
    ];

    #[test]
    fn one_pass_matches_the_per_row_oracle_on_dirty_lists() {
        // A fixed-seed generator (splitmix64): same lists on every run.
        let mut state = 0x4861_726b_u64;
        let mut below = |bound: usize| {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % bound as u64) as usize
        };
        let mut hits = std::collections::BTreeMap::<Option<String>, usize>::new();
        for _ in 0..3000 {
            let rows: Vec<Invocation> = (0..below(9))
                .map(|_| Invocation {
                    phrase: DIRTY[below(DIRTY.len())].to_string(),
                    aliases: (0..below(5))
                        .map(|_| DIRTY[below(DIRTY.len())].to_string())
                        .collect(),
                    expansion: ["", "text", "text", "text"][below(4)].to_string(),
                    scope: Scope::Anywhere,
                })
                .collect();
            let reasons = skip_reasons(&rows);
            assert_eq!(reasons.len(), rows.len());
            for (index, reason) in reasons.iter().enumerate() {
                let expected = skip_reason_oracle(&rows, index);
                assert_eq!(*reason, expected.as_deref(), "row {index} of {rows:?}");
                *hits.entry(expected).or_default() += 1;
            }
        }
        // Every outcome was exercised: five warnings plus "no warning".
        assert_eq!(hits.len(), 6, "{hits:?}");
        assert!(hits.values().all(|&count| count > 100), "{hits:?}");
    }

    #[test]
    fn a_key_has_as_many_words_as_the_tokenizer_counts() {
        for phrase in DIRTY {
            assert_eq!(
                word_count(&hark_spellbook::normalized_phrase(phrase)),
                hark_spellbook::phrase_word_count(phrase),
                "{phrase:?}"
            );
        }
    }

    #[test]
    fn an_armed_entry_has_no_warning() {
        let rows = entries(&[("access granted", "the paragraph")]);
        assert_eq!(skip_reason(&rows, 0), None);
    }

    #[test]
    fn skip_reason_names_each_way_an_entry_can_be_dead() {
        let one_word = entries(&[("granted", "text")]);
        assert!(skip_reason(&one_word, 0).unwrap().contains("two words"));

        let empty = entries(&[("access granted", "")]);
        assert!(skip_reason(&empty, 0).unwrap().contains("no text"));

        // Hyphens split, so this clears the two-word gate like the expander.
        let hyphen = entries(&[("access-granted", "text")]);
        assert_eq!(skip_reason(&hyphen, 0), None);
    }

    #[test]
    fn only_the_later_duplicate_is_flagged() {
        // First wins in the expander, so the first row is the live one and
        // must not be marked dead.
        let rows = entries(&[("access granted", "first"), ("Access-Granted!", "second")]);
        assert_eq!(skip_reason(&rows, 0), None);
        assert!(skip_reason(&rows, 1).unwrap().contains("already uses"));
    }

    #[test]
    fn an_earlier_alternate_shadows_a_later_primary_trigger() {
        let mut rows = entries(&[("commit and", "first"), ("come in and", "second")]);
        rows[0].aliases.push("come in and".to_string());

        assert_eq!(skip_reason(&rows, 0), None);
        assert!(skip_reason(&rows, 1).unwrap().contains("already uses"));
    }

    #[test]
    fn a_bad_alternate_warns_without_calling_the_invocation_dead() {
        let mut rows = entries(&[("commit and", "text")]);
        rows[0].aliases.push("and".to_string());

        let warning = skip_reason(&rows, 0).expect("the bad alternate is visible");
        assert!(warning.contains("alternate"));
        assert!(warning.contains("two words"));
    }

    #[test]
    fn an_alternate_after_a_too_short_one_still_shadows_later_rows() {
        let mut rows = entries(&[("commit and", "first"), ("come in and", "second")]);
        rows[0].aliases = vec!["and".to_string(), "come in and".to_string()];

        assert!(skip_reason(&rows, 0).unwrap().contains("two words"));
        assert!(skip_reason(&rows, 1).unwrap().contains("already uses"));
    }
}
