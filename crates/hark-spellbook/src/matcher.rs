//! Term precomputation and window matching.
//!
//! Every term word takes one of two paths, decided at construction:
//! - **exact-only**: words with digits or of <= 3 chars (Double Metaphone
//!   codes degenerate at short lengths and cannot encode digits), matched
//!   by case-insensitive equality;
//! - **phonetic**: Double Metaphone code equality (primary or alternate on
//!   either side). The Spellbook can restore accents on an exact ASCII
//!   spelling. Fuzzy matches require Jaro-Winkler confirmation.

use crate::tokenize::{separator, tokenize, Token};
use rphonetic::{DoubleMetaphone, Encoder};

/// Jaro-Winkler confirmation threshold after a phonetic-code match.
/// Research-informed guess, tuned at the CP6 interactive gate; promote to
/// config only if real usage demands it.
///
/// Callers pass their own threshold to [`window_matches`] because the two
/// consumers carry different blast radii: a spellbook false positive
/// corrupts one word, an invocation false positive pastes a paragraph.
pub(crate) const JW_CONFIRM_THRESHOLD: f64 = 0.85;

/// Double Metaphone primary + alternate codes. Empty means exact-only.
#[derive(Default)]
pub(crate) struct Codes {
    primary: String,
    alternate: String,
}

/// One-to-one Latin accent folds. Unlike the encoder's lossy substitutions,
/// these can also confirm an otherwise identical ASCII transcription.
fn latin_base(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'é' | 'è' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'í' | 'ì' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
        'ţ' | 'ť' | 'ŧ' | 'ț' => 't',
        'ú' | 'ù' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => c,
    }
}

/// Fold a word into the ASCII subset Double Metaphone is defined over.
///
/// **Only pass ASCII to rphonetic.** Its byte slicing can panic on a
/// multibyte character such as the apostrophe in `it’s`, taking down the
/// pipeline worker.
///
/// Typographic punctuation folds to its ASCII twin rather than being dropped,
/// so `it’s` from a cleanup model encodes exactly as `it's` typed by hand:
/// those differ only in rendering and must not differ in matching. Accented
/// Latin letters fold to their base letter, which is what rphonetic already
/// did for them ("müller" and "muller" share a code) and is worth keeping.
/// A character outside this table makes the whole token exact-only.
/// Dropping it could allow a prefix match to consume unrelated text.
fn ascii_fold(lower: &str) -> Option<String> {
    lower
        .chars()
        .map(|c| match latin_base(c) {
            c if c.is_ascii() => Some(c),
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => Some('\''),
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => Some('"'),
            '\u{2010}'..='\u{2015}' | '\u{2212}' => Some('-'),
            'æ' => Some('a'),
            'œ' => Some('o'),
            'ß' => Some('s'),
            _ => None,
        })
        .collect()
}

pub(crate) fn encode(dm: &DoubleMetaphone, lower: &str) -> Codes {
    let folded;
    let ascii = if lower.is_ascii() {
        lower
    } else {
        let Some(word) = ascii_fold(lower) else {
            return Codes::default();
        };
        folded = word;
        &folded
    };
    Codes {
        primary: dm.encode(ascii),
        alternate: dm.encode_alternate(ascii),
    }
}

/// One comparable word of a term.
struct TermWord {
    token: Token,
    /// `None` routes the word down the exact-only path.
    codes: Option<Codes>,
}

/// One spellbook term, precomputed for matching.
pub(crate) struct TermEntry {
    /// The replacement text, verbatim: canonical spelling includes its own
    /// casing, and that is the point of the spellbook.
    pub canonical: String,
    pub alias: bool,
    words: Vec<TermWord>,
}

impl TermEntry {
    /// The window size this term needs, in tokens.
    pub fn word_count(&self) -> usize {
        self.words.len()
    }

    /// The term's words, lowercased, in window order.
    pub fn word_texts(&self) -> impl Iterator<Item = &str> {
        self.words.iter().map(|w| w.token.lower.as_str())
    }

    /// An alias can supply missing punctuation ("see sharp" -> "C#").
    /// Otherwise the symbols in a term must already be present, including
    /// inside phrases such as "C# SDK". Keep ignoring incidental commas
    /// and spacing, as in "hark, stt" for "hark-stt".
    pub fn punctuation_matches(&self, text: &str, tokens: &[Token], end: usize) -> bool {
        if self.alias {
            return true;
        }
        let last = self.words.len() - 1;
        let prefix = &self.canonical[..self.words[0].token.start];
        let suffix = &self.canonical[self.words[last].token.end..];
        if !text[..tokens[0].start].ends_with(prefix) || !text[end..].starts_with(suffix) {
            return false;
        }
        let incidental = |c| separator(c) || c == ',';
        self.words
            .windows(2)
            .zip(tokens.windows(2))
            .all(|(term, heard)| {
                let expected = &self.canonical[term[0].token.end..term[1].token.start];
                let actual = &text[heard[0].end..heard[1].start];
                expected.trim_matches(incidental) == actual.trim_matches(incidental)
            })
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
                .map(|t| term_word(dm, t))
                .collect();
            if words.is_empty() {
                return None;
            }
            Some(TermEntry {
                canonical: term.clone(),
                alias: false,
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
        // A missing TOML target defaults to "". Never let its aliases
        // delete dictation. Nonblank symbol-only replacements are valid.
        .filter(|(term, _)| !term.trim().is_empty())
        .flat_map(|(term, aliases)| {
            aliases.iter().filter_map(move |alias| {
                let words: Vec<TermWord> = tokenize(alias)
                    .into_iter()
                    .map(|token| TermWord { token, codes: None })
                    .collect();
                if words.is_empty() {
                    return None;
                }
                Some(TermEntry {
                    canonical: term.clone(),
                    alias: true,
                    words,
                })
            })
        })
        .collect();
    aliases.sort_by_key(|e| std::cmp::Reverse(e.word_count()));
    aliases
}

fn term_word(dm: &DoubleMetaphone, token: Token) -> TermWord {
    let lower = &token.lower;
    let phonetic_eligible = lower.chars().count() >= 4 && lower.chars().all(|c| c.is_alphabetic());
    let codes = if phonetic_eligible {
        let codes = encode(dm, lower);
        // An unencodable word (empty code) degrades to exact-only rather
        // than matching everything else that encodes to "".
        (!codes.primary.is_empty()).then_some(codes)
    } else {
        None
    };
    TermWord { token, codes }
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
    matched_end(entry, tokens, token_codes, min_jw, false).is_some()
}

/// Only the final word of a spelling correction may match by its stem.
/// Stopping the splice there keeps the original suffix bytes. An interior
/// possessive would be swallowed by the splice, so it must match literally.
pub(crate) fn matched_end(
    entry: &TermEntry,
    tokens: &[Token],
    token_codes: &[Codes],
    min_jw: f64,
    spelling_correction: bool,
) -> Option<usize> {
    debug_assert_eq!(entry.words.len(), tokens.len());
    let mut end = tokens.last()?.end;
    for (word, (token, codes)) in entry.words.iter().zip(tokens.iter().zip(token_codes)) {
        let mut heard = token.lower.as_str();
        if spelling_correction && !entry.alias && token.end == end && word.token.lower != heard {
            heard = token.stem();
            end = token.stem_end;
        }
        if !word_matches(word, heard, codes, min_jw, spelling_correction) {
            return None;
        }
    }
    Some(end)
}

fn word_matches(
    word: &TermWord,
    heard: &str,
    token_codes: &Codes,
    min_jw: f64,
    spelling_correction: bool,
) -> bool {
    // Equal spellings match on either path (and need no JW confirm).
    if word.token.lower == heard {
        return true;
    }
    let Some(term_codes) = &word.codes else {
        return false; // exact-only, and equality already failed
    };
    // A path or compound like "granted/denied" can share the prefix's
    // entire phonetic code. Never let a fuzzy hit consume the rest.
    if !codes_intersect(term_codes, token_codes) || !heard.chars().all(char::is_alphabetic) {
        return false;
    }
    // Two omitted accents alone can put Dvořák/dvorak below 0.85. Restore
    // accents only on a full letter-for-letter match in the Spellbook.
    // Fuzzy matches and invocation triggers always score the original words.
    let term = &word.token.lower;
    if spelling_correction
        && !term.is_ascii()
        && heard.is_ascii()
        && term.chars().map(latin_base).eq(heard.chars())
    {
        return true;
    }
    strsim::jaro_winkler(term, heard) >= min_jw
}

/// Mean Jaro-Winkler similarity between this term's words and a same-length
/// token window, ignoring phonetic codes entirely. Powers the "you were
/// close" hint in the Invocations test panel; never a matching decision.
pub(crate) fn window_similarity(entry: &TermEntry, tokens: &[Token]) -> f64 {
    debug_assert_eq!(entry.words.len(), tokens.len());
    let total: f64 = entry
        .words
        .iter()
        .zip(tokens)
        .map(|(word, token)| strsim::jaro_winkler(&word.token.lower, &token.lower))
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
