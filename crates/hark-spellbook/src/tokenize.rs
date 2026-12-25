//! Transcript tokenization: word cores with byte spans.
//!
//! A token is the comparable core of a word. Leading/trailing punctuation
//! is never part of the span, so replacement (splicing canonical text over
//! core spans) preserves it without any reattachment step. Hyphens and dashes
//! split a chunk into separate tokens so hyphen-split spellbook terms
//! ("hark-stt") match both "hark stt" and "hark-stt" with one window size.

/// One comparable word from the transcript: the byte span of its core in
/// the original text (original casing preserved there) plus a lowercased
/// copy for comparison.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Token {
    /// Byte offset of the core's first char in the original text.
    pub start: usize,
    /// Byte offset one past the core's last char.
    pub end: usize,
    /// Original byte offset before a possessive, or `end` for other words.
    pub stem_end: usize,
    /// Lowercased comparison copy with straight apostrophes.
    pub lower: String,
}

impl Token {
    /// A spellbook correction may end before a possessive. Exact aliases,
    /// contractions and invocation triggers still compare the full token.
    pub fn stem(&self) -> &str {
        if self.stem_end == self.end {
            &self.lower
        } else {
            &self.lower[..self.lower.len() - "'s".len()]
        }
    }
}

fn has_possessive(lower: &str) -> bool {
    lower.strip_suffix("'s").is_some_and(|stem| {
        !matches!(
            stem,
            "it" | "he"
                | "she"
                | "that"
                | "there"
                | "here"
                | "who"
                | "what"
                | "when"
                | "where"
                | "why"
                | "how"
                | "let"
        )
    })
}

pub(crate) fn separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}')
}

/// Byte offset of `slice` within `parent`. Only valid for subslices of
/// `parent`. Both splitting and `trim_matches` preserve the original subslice.
fn offset_in(parent: &str, slice: &str) -> usize {
    slice.as_ptr() as usize - parent.as_ptr() as usize
}

pub(crate) fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    for segment in text.split(separator) {
        let core = segment.trim_matches(|c: char| !c.is_alphanumeric());
        if core.is_empty() {
            continue; // all punctuation (or empty between separators)
        }
        let start = offset_in(text, core);
        let end = start + core.len();
        let mut lower = core.to_lowercase();
        if !lower.is_ascii() {
            lower = lower.replace(['‘', '’'], "'");
        }
        // A typographic apostrophe occupies three bytes in the original.
        // Derive splice boundaries only from that original, never from lower.
        let stem_end = if has_possessive(&lower) {
            end - core
                .chars()
                .rev()
                .take(2)
                .map(char::len_utf8)
                .sum::<usize>()
        } else {
            end
        };
        tokens.push(Token {
            start,
            end,
            stem_end,
            lower,
        });
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The core texts, as sliced from the original via the spans.
    fn cores<'a>(text: &'a str, tokens: &[Token]) -> Vec<&'a str> {
        tokens.iter().map(|t| &text[t.start..t.end]).collect()
    }

    #[test]
    fn plain_words_span_their_full_text() {
        let text = "hello world";
        let tokens = tokenize(text);
        assert_eq!(cores(text, &tokens), vec!["hello", "world"]);
        assert_eq!(tokens[0].start, 0);
        assert_eq!(tokens[1].start, 6);
    }

    #[test]
    fn surrounding_punctuation_stays_outside_the_span() {
        let text = "(modero) \"quoted\" 'apos'";
        let tokens = tokenize(text);
        assert_eq!(cores(text, &tokens), vec!["modero", "quoted", "apos"]);
    }

    #[test]
    fn interior_apostrophe_stays_in_the_core() {
        let text = "don't stop";
        assert_eq!(cores(text, &tokenize(text)), vec!["don't", "stop"]);
    }

    #[test]
    fn hyphenated_chunks_split_into_separate_tokens() {
        let text = "run hark-stt now";
        let tokens = tokenize(text);
        assert_eq!(cores(text, &tokens), vec!["run", "hark", "stt", "now"]);
        // The split tokens keep true positions: "stt" starts after "hark-".
        assert_eq!(&text[tokens[1].start..tokens[2].end], "hark-stt");
    }

    #[test]
    fn hyphenated_chunk_with_punctuation_trims_each_segment() {
        let text = "(hark-stt),";
        assert_eq!(cores(text, &tokenize(text)), vec!["hark", "stt"]);
    }

    #[test]
    fn unicode_words_survive_with_correct_spans() {
        let text = "müller café.";
        let tokens = tokenize(text);
        assert_eq!(cores(text, &tokens), vec!["müller", "café"]);
        assert_eq!(tokens[0].lower, "müller");
    }

    #[test]
    fn casing_is_preserved_in_spans_and_lowered_in_copies() {
        let text = "Modero VOSSBURG";
        let tokens = tokenize(text);
        assert_eq!(cores(text, &tokens), vec!["Modero", "VOSSBURG"]);
        assert_eq!(tokens[0].lower, "modero");
        assert_eq!(tokens[1].lower, "vossburg");
    }

    #[test]
    fn empty_and_all_punctuation_inputs_yield_no_tokens() {
        assert!(tokenize("").is_empty());
        assert!(tokenize("   ").is_empty());
        assert!(tokenize("... -- !?").is_empty());
    }

    #[test]
    fn repeated_whitespace_and_newlines_are_skipped() {
        let text = "a   b\t\nc";
        let tokens = tokenize(text);
        assert_eq!(cores(text, &tokens), vec!["a", "b", "c"]);
        assert_eq!(tokens[2].start, 7);
    }

    #[test]
    fn digits_are_core_material() {
        let text = "nova-3 v2";
        let tokens = tokenize(text);
        assert_eq!(cores(text, &tokens), vec!["nova", "3", "v2"]);
    }
}
