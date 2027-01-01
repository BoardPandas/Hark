//! Words the phonetic pass must leave alone: ordinary English, and the words
//! of the user's own terms.
//!
//! Sounding alike is not evidence of a mishearing when what was heard is a
//! real word. "support" shares both its Double Metaphone code (codes stop at
//! four letters) and most of its spelling with "Supportforge", so the matcher
//! alone rewrote every "support" the user said; "could" became "cloud" and
//! then "claude" the same way. No threshold separates those from genuine
//! mishearings, which score the same. Being a word does.

use crate::matcher::TermEntry;
use crate::tokenize::Token;
use std::collections::HashSet;
use std::sync::LazyLock;

/// 63k common English words of four or more letters, lowercase and sorted
/// (SCOWL size 50, all dialects; see `THIRD_PARTY_NOTICES.md`). Shorter words
/// are covered by [`MIN_REWRITABLE_CHARS`].
static ENGLISH: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    include_str!("../data/english_words.txt")
        .lines()
        .collect::<Vec<_>>()
});

/// Heard words shorter than this are never rewritten by sound. Term words this
/// short are already exact-only, for the same reason: Double Metaphone has too
/// little to work with, so "SLA" would match a term "Sila".
const MIN_REWRITABLE_CHARS: usize = 4;

/// The vocabulary one [`crate::Corrector`] treats as correctly heard.
pub(crate) struct KnownWords {
    terms: HashSet<String>,
}

impl KnownWords {
    /// Loads the English list here so the first dictation does not pay for it.
    pub fn new(entries: &[TermEntry]) -> KnownWords {
        LazyLock::force(&ENGLISH);
        KnownWords {
            terms: entries
                .iter()
                .flat_map(TermEntry::word_texts)
                .map(str::to_string)
                .collect(),
        }
    }

    /// True when applying `entry` to this window would change something that
    /// sound says nothing about: a word that was already right, or an email
    /// address, URL, path or number, which is one token here and whose code is
    /// only that of its first letters ("support@example.com" reads as
    /// "support"). A word equal to the term's own is not being changed.
    pub fn forbids(&self, entry: &TermEntry, tokens: &[Token]) -> bool {
        entry.word_texts().zip(tokens).any(|(term, token)| {
            term != token.lower && term != token.stem() && self.contains(token.stem())
        })
    }

    fn contains(&self, stem: &str) -> bool {
        stem.chars().count() < MIN_REWRITABLE_CHARS
            || !stem.chars().all(char::is_alphabetic)
            || self.terms.contains(stem)
            || is_english(stem)
    }
}

/// An ordinary English word of at least [`MIN_REWRITABLE_CHARS`] letters.
/// `stem` is lowercase.
pub(crate) fn is_english(stem: &str) -> bool {
    ENGLISH.binary_search(&stem).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_list_is_sorted_lowercase_and_long_enough() {
        // `binary_search` silently misses words in an unsorted list, and a
        // CRLF checkout must not leave a '\r' on every entry.
        assert!(ENGLISH.len() > 60_000, "{}", ENGLISH.len());
        assert!(ENGLISH.windows(2).all(|w| w[0] < w[1]));
        assert!(ENGLISH
            .iter()
            .all(|w| w.len() >= MIN_REWRITABLE_CHARS && w.bytes().all(|b| b.is_ascii_lowercase())));
    }
}
