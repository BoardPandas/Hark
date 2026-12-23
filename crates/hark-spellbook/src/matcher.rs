//! Term precomputation and window matching.
//!
//! Every term word takes one of two paths, decided at construction:
//! - **exact-only**: words with digits or of <= 3 chars (Double Metaphone
//!   codes degenerate at short lengths and cannot encode digits), matched
//!   by case-insensitive equality;
//! - **phonetic**: Double Metaphone code equality (primary or alternate on
//!   either side) confirmed by a Jaro-Winkler score, the false-positive
//!   guard.

use crate::tokenize::{tokenize, Token};
use rphonetic::{DoubleMetaphone, Encoder};

/// Jaro-Winkler confirmation threshold after a phonetic-code match.
/// Research-informed guess, tuned at the CP6 interactive gate; promote to
/// config only if real usage demands it.
///
/// Callers pass their own threshold to [`window_matches`] because the two
/// consumers carry different blast radii: a spellbook false positive
/// corrupts one word, an invocation false positive pastes a paragraph.
pub(crate) const JW_CONFIRM_THRESHOLD: f64 = 0.85;

/// Double Metaphone primary + alternate codes.
pub(crate) struct Codes {
    primary: String,
    alternate: String,
}

/// Fold a word into the ASCII subset Double Metaphone is defined over.
///
/// **Nothing non-ASCII may reach rphonetic.** rphonetic 4.0.0 indexes its
/// input by byte while assuming one char is one byte, so a multi-byte
/// character can put a slice boundary inside a character and panic
/// (`double_metaphone.rs:234`, "byte index N is not a char boundary"). That
/// panic killed the pipeline worker thread outright, which left the app stuck
/// on "Processing…" until it was force-quit — and the trigger was as ordinary
/// as the word "it's", because cleanup models write a typographic apostrophe.
///
/// Typographic punctuation folds to its ASCII twin rather than being dropped,
/// so `it’s` from a cleanup model encodes exactly as `it's` typed by hand:
/// those differ only in rendering and must not differ in matching. Accented
/// Latin letters fold to their base letter, which is what rphonetic already
/// did for them ("müller" and "muller" share a code) and is worth keeping.
/// Anything else — other scripts, emoji — has no Double Metaphone meaning and
/// is dropped; a word left with an empty code degrades to exact-only matching,
/// which `term_word` already enforces on the term side.
fn ascii_fold(lower: &str) -> String {
    lower
        .chars()
        .filter_map(|c| match c {
            c if c.is_ascii() => Some(c),
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => Some('\''),
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => Some('"'),
            '\u{2010}'..='\u{2015}' | '\u{2212}' => Some('-'),
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'æ' => Some('a'),
            'é' | 'è' | 'ê' | 'ë' => Some('e'),
            'í' | 'ì' | 'î' | 'ï' => Some('i'),
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'œ' => Some('o'),
            'ú' | 'ù' | 'û' | 'ü' => Some('u'),
            'ñ' => Some('n'),
            'ç' => Some('c'),
            'ý' | 'ÿ' => Some('y'),
            'ß' => Some('s'),
            _ => None,
        })
        .collect()
}

pub(crate) fn encode(dm: &DoubleMetaphone, lower: &str) -> Codes {
    let ascii = ascii_fold(lower);
    Codes {
        primary: dm.encode(&ascii),
        alternate: dm.encode_alternate(&ascii),
    }
}

/// One comparable word of a term.
struct TermWord {
    lower: String,
    /// `None` routes the word down the exact-only path.
    codes: Option<Codes>,
}

/// One spellbook term, precomputed for matching.
pub(crate) struct TermEntry {
    /// The replacement text, verbatim: canonical spelling includes its own
    /// casing, and that is the point of the spellbook.
    pub canonical: String,
    words: Vec<TermWord>,
}

impl TermEntry {
    /// The window size this term needs, in tokens.
    pub fn word_count(&self) -> usize {
        self.words.len()
    }

    /// The term's words, lowercased, in window order.
    pub fn word_texts(&self) -> impl Iterator<Item = &str> {
        self.words.iter().map(|w| w.lower.as_str())
    }
}

/// Precompute entries from the configured terms. Terms that tokenize to
/// nothing (empty, all punctuation) are dropped. Entries come back sorted
/// longest word-count first, then longest char length, so multi-word terms
/// win overlaps (matching consumes tokens in this order).
pub(crate) fn build_entries(dm: &DoubleMetaphone, terms: &[String]) -> Vec<TermEntry> {
    let mut entries: Vec<TermEntry> = terms
        .iter()
        .filter_map(|term| {
            let words: Vec<TermWord> = tokenize(term)
                .into_iter()
                .map(|t| term_word(dm, t.lower))
                .collect();
            if words.is_empty() {
                return None;
            }
            Some(TermEntry {
                canonical: term.clone(),
                words,
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        b.word_count().cmp(&a.word_count()).then_with(|| {
            b.canonical
                .chars()
                .count()
                .cmp(&a.canonical.chars().count())
        })
    });
    entries
}

/// Precompute alias entries: every alias becomes a match window that splices
/// in its entry's canonical term.
///
/// Every word is forced down the exact-only path (`codes: None`), which is the
/// whole point of an alias. It exists precisely for pairs the phonetic matcher
/// will not reach — a proper noun split into unrelated words, or a provider
/// emitting a real English word, where the phonetic pass is deliberately
/// conservative. Giving aliases phonetic reach would re-import the fuzziness
/// they were added to bypass, and would make an alias for a common word
/// dangerous well beyond the word the user typed.
///
/// Sorted longest-first like [`build_entries`], so a longer alias wins an
/// overlap with a shorter one.
pub(crate) fn build_alias_entries(entries: &[(String, Vec<String>)]) -> Vec<TermEntry> {
    let mut aliases: Vec<TermEntry> = entries
        .iter()
        .flat_map(|(term, aliases)| {
            aliases.iter().filter_map(move |alias| {
                let words: Vec<TermWord> = tokenize(alias)
                    .into_iter()
                    .map(|t| TermWord {
                        lower: t.lower,
                        codes: None,
                    })
                    .collect();
                if words.is_empty() {
                    return None;
                }
                Some(TermEntry {
                    canonical: term.clone(),
                    words,
                })
            })
        })
        .collect();
    aliases.sort_by_key(|e| std::cmp::Reverse(e.word_count()));
    aliases
}

fn term_word(dm: &DoubleMetaphone, lower: String) -> TermWord {
    let phonetic_eligible = lower.chars().count() >= 4 && lower.chars().all(|c| c.is_alphabetic());
    let codes = if phonetic_eligible {
        let codes = encode(dm, &lower);
        // An unencodable word (empty code) degrades to exact-only rather
        // than matching everything else that encodes to "".
        (!codes.primary.is_empty()).then_some(codes)
    } else {
        None
    };
    TermWord { lower, codes }
}

/// Does this term match the token window? `token_codes` is parallel to
/// `tokens` (precomputed once per transcript, not per term). `min_jw` is the
/// caller's Jaro-Winkler confirmation threshold.
pub(crate) fn window_matches(
    entry: &TermEntry,
    tokens: &[Token],
    token_codes: &[Codes],
    min_jw: f64,
) -> bool {
    debug_assert_eq!(entry.words.len(), tokens.len());
    entry
        .words
        .iter()
        .zip(tokens.iter().zip(token_codes))
        .all(|(word, (token, codes))| word_matches(word, token, codes, min_jw))
}

fn word_matches(word: &TermWord, token: &Token, token_codes: &Codes, min_jw: f64) -> bool {
    // Equal spellings match on either path (and need no JW confirm).
    if word.lower == token.lower {
        return true;
    }
    let Some(term_codes) = &word.codes else {
        return false; // exact-only, and equality already failed
    };
    codes_intersect(term_codes, token_codes)
        && strsim::jaro_winkler(&word.lower, &token.lower) >= min_jw
}

/// Mean Jaro-Winkler similarity between this term's words and a same-length
/// token window, ignoring phonetic codes entirely. Powers the "you were
/// close" hint in the Invocations test panel; never a matching decision.
pub(crate) fn window_similarity(entry: &TermEntry, tokens: &[Token]) -> f64 {
    if entry.words.is_empty() || entry.words.len() != tokens.len() {
        return 0.0;
    }
    let total: f64 = entry
        .words
        .iter()
        .zip(tokens)
        .map(|(word, token)| strsim::jaro_winkler(&word.lower, &token.lower))
        .sum();
    total / entry.words.len() as f64
}

/// Any non-empty code equal on both sides. Empty codes (unencodable input)
/// never match anything.
fn codes_intersect(a: &Codes, b: &Codes) -> bool {
    let pairs = [
        (&a.primary, &b.primary),
        (&a.primary, &b.alternate),
        (&a.alternate, &b.primary),
        (&a.alternate, &b.alternate),
    ];
    pairs.iter().any(|(x, y)| !x.is_empty() && x == y)
}
