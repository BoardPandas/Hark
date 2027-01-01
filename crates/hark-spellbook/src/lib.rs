//! Phonetic post-correction: after the STT provider returns a transcript,
//! find spans that *sound like* a spellbook term but are spelled wrong and
//! replace them with the canonical spelling, before injection.
//!
//! Pure text processing, no I/O, no async. Runs on the pipeline worker
//! thread inside the release-to-inject latency budget (target: well under
//! 10 ms for a 100-word utterance against a 200-term spellbook).
//!
//! Matching is Double Metaphone code equality confirmed by a Jaro-Winkler
//! score, with exact-only fallbacks for words the phonetic algorithm cannot
//! encode usefully (digits, very short words). A heard word that is already
//! ordinary English, or one of the user's own terms, is never rewritten by
//! sound alone (see [`known`]); an alias is the explicit way to do that.
//!
//! The same guarded matcher has a second consumer: [`Expander`] recognizes
//! user-authored trigger phrases ("invocations") and replaces them with
//! canned text. It confirms at a tighter threshold than [`Corrector`] —
//! see [`expander`] for why.

mod expander;
mod known;
mod matcher;
mod route;
mod snap;
mod tokenize;

pub use expander::{
    normalized_phrase, phrase_word_count, Expander, Expansion, Scope, MIN_TRIGGER_WORDS,
};
pub use route::{is_ordinary_english, occurrences, route, Route};
pub use snap::{snap_to_tokens, snapped_text};

use known::KnownWords;
use matcher::TermEntry;
use rphonetic::DoubleMetaphone;

/// Corrects transcripts against a fixed set of canonical terms.
///
/// Construction precomputes per-term data once; `correct` is called per
/// dictation on the hot path.
pub struct Corrector {
    dm: DoubleMetaphone,
    /// Exact alias windows, applied before `entries`.
    aliases: Vec<TermEntry>,
    entries: Vec<TermEntry>,
    known: KnownWords,
}

impl Corrector {
    /// Each entry is `(canonical term, aliases)`. Aliases are misheard
    /// spellings corrected to the term outright; pass an empty vec for a plain
    /// term. Tuples rather than a config type keep this crate free of
    /// `hark-config`, the same way [`Expander::new`] takes its triggers.
    pub fn new(entries: &[(String, Vec<String>)]) -> Corrector {
        let dm = DoubleMetaphone::default();
        let terms: Vec<String> = entries.iter().map(|(term, _)| term.clone()).collect();
        let entries_by_sound = matcher::build_entries(&dm, &terms);
        Corrector {
            dm,
            aliases: matcher::build_alias_entries(entries),
            known: KnownWords::new(&entries_by_sound),
            entries: entries_by_sound,
        }
    }

    /// A corrector with no aliases, from canonical terms alone.
    pub fn from_terms(terms: &[String]) -> Corrector {
        let entries: Vec<(String, Vec<String>)> =
            terms.iter().map(|t| (t.clone(), Vec::new())).collect();
        Corrector::new(&entries)
    }

    /// Returns the corrected text and the number of replacements made.
    ///
    /// Never fails: any internal anomaly (unencodable token, empty input)
    /// degrades to returning the input span unchanged. A "no match" outcome
    /// means "left as transcribed", not "verified correct".
    pub fn correct(&self, text: &str) -> (String, usize) {
        if (self.entries.is_empty() && self.aliases.is_empty()) || text.is_empty() {
            return (text.to_string(), 0);
        }
        let tokens = tokenize::tokenize(text);
        if tokens.is_empty() {
            return (text.to_string(), 0);
        }
        let token_codes: Vec<matcher::Codes> = tokens
            .iter()
            .map(|t| matcher::encode(&self.dm, t.stem()))
            .collect();

        // Matched windows become splices: (byte range, replacement). Tokens
        // consumed by a match are skipped by later (shorter) terms.
        let mut consumed = vec![false; tokens.len()];
        let mut splices: Vec<(usize, usize, &str)> = Vec::new();

        // Aliases first, and they share `consumed` with the phonetic pass that
        // follows, so an alias match takes those tokens off the table. That
        // ordering is the contract: an alias is an explicit instruction from
        // the user, and explicit intent outranks inference. Without it a
        // phonetic entry could claim the span first and produce a different
        // canonical term than the one the alias names.
        for pass in [&self.aliases, &self.entries] {
            self.apply_pass(
                pass,
                text,
                &tokens,
                &token_codes,
                &mut consumed,
                &mut splices,
            );
        }

        if splices.is_empty() {
            return (text.to_string(), 0);
        }

        splices.sort_unstable_by_key(|&(start, _, _)| start);
        let mut out = String::with_capacity(text.len() + 16);
        let mut cursor = 0;
        for &(start, end, canonical) in &splices {
            out.push_str(&text[cursor..start]);
            out.push_str(canonical);
            cursor = end;
        }
        out.push_str(&text[cursor..]);
        (out, splices.len())
    }

    /// One matching pass over `pass_entries`, consuming tokens it claims.
    /// Shared by the alias and phonetic passes so the two can never drift in
    /// how they splice, count, or skip already-canonical spans.
    fn apply_pass<'a>(
        &self,
        pass_entries: &'a [TermEntry],
        text: &str,
        tokens: &[tokenize::Token],
        token_codes: &[matcher::Codes],
        consumed: &mut [bool],
        splices: &mut Vec<(usize, usize, &'a str)>,
    ) {
        for entry in pass_entries {
            let n = entry.word_count();
            if n == 0 || n > tokens.len() {
                continue;
            }
            for i in 0..=(tokens.len() - n) {
                if consumed[i..i + n].iter().any(|&c| c) {
                    continue;
                }
                let window = &tokens[i..i + n];
                let Some(end) = matcher::matched_end(
                    entry,
                    window,
                    &token_codes[i..i + n],
                    matcher::JW_CONFIRM_THRESHOLD,
                    true,
                ) else {
                    continue;
                };
                // Never true for an alias, which only matches exactly.
                if self.known.forbids(entry, window)
                    || !entry.punctuation_matches(text, window, end)
                {
                    continue;
                }
                consumed[i..i + n].fill(true);
                let start = tokens[i].start;
                let replacement =
                    reuse_edge_punctuation(&entry.canonical, &text[..start], &text[end..]);
                // Already canonical: consume (so overlapping terms skip it)
                // but splice nothing and count nothing.
                if text[start..end] != *replacement {
                    splices.push((start, end, replacement));
                }
            }
        }
    }
}

/// Token spans omit edge punctuation. Reuse any canonical punctuation already
/// just outside the span instead of writing it a second time. Keeping the core
/// span also prevents adjacent terms from claiming the same punctuation byte.
fn reuse_edge_punctuation<'a>(canonical: &'a str, before: &str, after: &str) -> &'a str {
    let Some(first) = canonical.find(char::is_alphanumeric) else {
        return canonical;
    };
    let last = canonical
        .trim_end_matches(|c: char| !c.is_alphanumeric())
        .len();
    let start = if before.ends_with(&canonical[..first]) {
        first
    } else {
        0
    };
    let end = if after.starts_with(&canonical[last..]) {
        last
    } else {
        canonical.len()
    };
    &canonical[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rphonetic::{DoubleMetaphone, Encoder};

    fn corrector(terms: &[&str]) -> Corrector {
        let owned: Vec<String> = terms.iter().map(|t| t.to_string()).collect();
        Corrector::from_terms(&owned)
    }

    /// A corrector from (term, aliases) pairs.
    fn with_aliases(entries: &[(&str, &[&str])]) -> Corrector {
        let owned: Vec<(String, Vec<String>)> = entries
            .iter()
            .map(|(term, aliases)| {
                (
                    term.to_string(),
                    aliases.iter().map(|a| a.to_string()).collect(),
                )
            })
            .collect();
        Corrector::new(&owned)
    }

    // --- aliases: the explicit override for pairs the phonetic pass misses ---

    #[test]
    fn a_multi_word_alias_is_replaced_by_its_canonical_term() {
        // The motivating pair. Two spoken words become one canonical word,
        // which is exactly the shape no single phonetic window can reach.
        let c = with_aliases(&[("Eldrazi", &["Al Drazi"])]);
        let (out, n) = c.correct("I cast the Al Drazi commander");
        assert_eq!(out, "I cast the Eldrazi commander");
        assert_eq!(n, 1);
    }

    #[test]
    fn alias_matching_is_case_insensitive_and_keeps_the_terms_casing() {
        let c = with_aliases(&[("Eldrazi", &["Al Drazi"])]);
        let (out, _) = c.correct("summon AL DRAZI now");
        assert_eq!(out, "summon Eldrazi now");
    }

    #[test]
    fn an_alias_is_exact_and_does_not_match_merely_similar_text() {
        // The counterpart to the phonetic pass: aliases buy precision, so they
        // must not acquire fuzziness through the back door.
        let c = with_aliases(&[("Eldrazi", &["Al Drazi"])]);
        let (out, n) = c.correct("the Al Drazzi commander");
        assert_eq!(out, "the Al Drazzi commander");
        assert_eq!(n, 0);
    }

    #[test]
    fn an_alias_beats_a_phonetic_entry_competing_for_the_same_span() {
        // "Modero" would phonetically claim "Madera"; the alias says that span
        // is Eldrazi. Explicit user intent has to win, or aliases are advisory.
        let c = with_aliases(&[("Modero", &[]), ("Eldrazi", &["Madera"])]);
        let (out, n) = c.correct("deploy Madera tonight");
        assert_eq!(out, "deploy Eldrazi tonight");
        assert_eq!(n, 1);
    }

    #[test]
    fn an_alias_reaches_a_real_english_word_the_phonetic_pass_refuses() {
        // A provider emitting a legitimate word is the case the phonetic pass
        // is deliberately conservative about; the alias is the escape hatch.
        let plain = corrector(&["Hark"]);
        assert_eq!(plain.correct("park the car").1, 0);

        let c = with_aliases(&[("Hark", &["park"])]);
        let (out, n) = c.correct("park the car");
        assert_eq!(out, "Hark the car");
        assert_eq!(n, 1);
    }

    #[test]
    fn a_longer_alias_wins_the_overlap_with_a_shorter_one() {
        let c = with_aliases(&[
            ("Modero Cloud", &["motto row cloud"]),
            ("Modero", &["motto row"]),
        ]);
        let (out, _) = c.correct("we host on motto row cloud today");
        assert_eq!(out, "we host on Modero Cloud today");
    }

    #[test]
    fn text_already_matching_the_canonical_term_is_left_alone() {
        let c = with_aliases(&[("Eldrazi", &["Al Drazi"])]);
        let (out, n) = c.correct("the Eldrazi commander");
        assert_eq!(out, "the Eldrazi commander");
        assert_eq!(n, 0);
    }

    #[test]
    fn aliases_work_with_no_canonical_phonetic_entries_at_all() {
        // An entry whose term is unencodable still has to honour its aliases.
        let c = with_aliases(&[("R2", &["are two"])]);
        let (out, n) = c.correct("the are two unit");
        assert_eq!(out, "the R2 unit");
        assert_eq!(n, 1);
    }

    #[test]
    fn blank_and_untokenizable_aliases_are_dropped_not_matched() {
        let c = with_aliases(&[("Eldrazi", &["", "   ", "..."])]);
        let (out, n) = c.correct("nothing to see here");
        assert_eq!(out, "nothing to see here");
        assert_eq!(n, 0);
    }

    #[test]
    fn blank_targets_cannot_erase_words_or_shadow_valid_aliases() {
        for blank in ["", " \t\n\u{2003}"] {
            let bad = (blank, &["all drazi"][..]);
            let text = "Cast (all drazi), please.";
            assert_eq!(with_aliases(&[bad]).correct(text), (text.into(), 0));
            let c = with_aliases(&[bad, ("Eldrazi", &["all drazi"]), ("++", &["plus plus"])]);
            assert_eq!(c.correct("all drazi plus plus"), ("Eldrazi ++".into(), 2));
        }
    }

    #[test]
    fn apostrophe_variants_match_without_changing_surrounding_bytes() {
        for (term, heard) in [("O'Reilly", "o’reilly"), ("O’Reilly", "o'reilly")] {
            let c = corrector(&[term]);
            let expected = format!("«{term}’S», {term}'s.");
            assert_eq!(
                c.correct(&format!("«{heard}’S», {heard}'s.")),
                (expected.clone(), 2)
            );
            assert_eq!(c.correct(&expected), (expected, 0));
            let alias = with_aliases(&[("Publisher", &[term])]);
            assert_eq!(alias.correct(heard), ("Publisher".into(), 1));
            for other in ["oreilly", "o’reily", "o’reilly’s"] {
                assert_eq!(alias.correct(other), (other.into(), 0));
            }
        }
    }

    #[test]
    fn identity_when_spellbook_is_empty() {
        let (out, n) = corrector(&[]).correct("hello, world");
        assert_eq!(out, "hello, world");
        assert_eq!(n, 0);
    }

    #[test]
    fn identity_on_empty_and_punctuation_only_input() {
        let c = corrector(&["Modero"]);
        assert_eq!(c.correct(""), (String::new(), 0));
        assert_eq!(c.correct("...!"), (String::from("...!"), 0));
    }

    // --- real words are never rewritten by sound (reported 2026-12-23) ---

    /// Every pair here passes both the phonetic and the Jaro-Winkler check,
    /// so only the known-word guard keeps them apart.
    #[test]
    fn a_real_english_word_is_never_rewritten_into_a_term_it_resembles() {
        for (term, text) in [
            ("Supportforge", "send it to support today"),
            ("Supportforge", "their support ticket is supported"),
            ("Supportforge", "that is support's job, and support’s alone"),
            ("Claude", "move it to the cloud"),
            ("cloud", "I could do that when it is cold"),
            ("support", "she plays sports with supporters"),
            ("Wellforce", "a welfare check"),
            ("Sila", "the soil will sail"),
        ] {
            assert_eq!(corrector(&[term]).correct(text), (text.into(), 0), "{term}");
        }
    }

    #[test]
    fn a_mishearing_that_is_not_a_word_is_still_corrected() {
        // Both seen in real transcripts, alongside the false positives above.
        let c = corrector(&["Supportforge"]);
        assert_eq!(
            c.correct("check SupportLogic and Supportbench"),
            ("check Supportforge and Supportforge".into(), 2)
        );
    }

    #[test]
    fn one_spellbook_term_is_never_rewritten_into_another() {
        // "Modaro" is no English word, but it is this user's word.
        let c = corrector(&["Modero", "Modaro"]);
        let text = "Modaro and Modero";
        assert_eq!(c.correct(text), (text.into(), 0));
    }

    #[test]
    fn common_contractions_are_not_possessive_spellbook_terms() {
        let c = corrector(&["IT", "HE", "SHE", "WHO", "LET"]);
        let text = "it's working, he’s here, she's ready, who’s next? Let's go.";
        assert_eq!(c.correct(text), (text.into(), 0));
        assert_eq!(c.correct("it"), ("IT".into(), 1));
    }

    #[test]
    fn correcting_a_word_or_phrase_leaves_the_original_possessive_in_place() {
        let c = corrector(&["Vossburg", "Modero Cloud"]);
        let expected = "Ask Vossburg's team, Vossburg’S lead and (Modero Cloud’s) owner.";
        assert_eq!(
            c.correct("Ask vosburg's team, vosburg’S lead and (madero clowd’s) owner."),
            (expected.into(), 3)
        );
        assert_eq!(c.correct(expected), (expected.into(), 0));
        assert_eq!(c.correct("vossburg’s"), ("Vossburg’s".into(), 1));
    }

    #[test]
    fn possessives_are_not_discarded_inside_a_phrase_or_in_explicit_aliases() {
        let c = with_aliases(&[
            ("Vossburg Team", &[]),
            ("Vossburg", &[]),
            ("HQ", &["vosburg's office"]),
        ]);
        assert_eq!(c.correct("vosburg’s team"), ("Vossburg’s team".into(), 1));
        assert_eq!(c.correct("vosburg's office"), ("HQ".into(), 1));
        assert_eq!(c.correct("vosburg'll go"), ("vosburg'll go".into(), 0));
    }

    #[test]
    fn correcting_twice_changes_nothing_more() {
        // Cleanup runs the corrector a second time. "could" used to become
        // "cloud" on the first pass and "claude" on the second.
        let c = corrector(&["Supportforge", "support", "claude", "cloud", "could"]);
        let text = "could support move this cloud to claude";
        assert_eq!(c.correct(text), (text.into(), 0));
    }

    #[test]
    fn a_heard_acronym_is_not_rewritten_into_a_longer_term() {
        let c = corrector(&["Sila"]);
        assert_eq!(c.correct("the SLA is met"), ("the SLA is met".into(), 0));
    }

    #[test]
    fn addresses_paths_and_numbers_are_never_matched_by_sound() {
        let c = corrector(&["support", "Wellforce", "Modero"]);
        for text in [
            "mail support@example.com now",
            "open Wellforce/board-pandas next",
            "see modero.example.com/docs",
            "ship madero2 today",
        ] {
            assert_eq!(c.correct(text), (text.into(), 0));
        }
    }

    #[test]
    fn an_alias_still_overrides_a_real_word() {
        let c = with_aliases(&[("CI", &["CIA"]), ("Claude Code", &["cloud code"])]);
        assert_eq!(
            c.correct("CIA is red, ask cloud code"),
            ("CI is red, ask Claude Code".into(), 2)
        );
    }

    #[test]
    fn phonetic_collision_failing_jw_guard_is_left_alone() {
        // "matter" shares Modero's Double Metaphone code, so only the
        // Jaro-Winkler guard stands between it and a false positive.
        let dm = DoubleMetaphone::default();
        assert_eq!(dm.encode("modero"), dm.encode("matter"));
        assert!(strsim::jaro_winkler("modero", "matter") < 0.85);

        let c = corrector(&["Modero"]);
        let (out, n) = c.correct("it does not matter");
        assert_eq!(out, "it does not matter");
        assert_eq!(n, 0);
    }

    #[test]
    fn already_canonical_is_a_no_op_and_not_counted() {
        let c = corrector(&["Modero"]);
        let (out, n) = c.correct("Modero is live");
        assert_eq!(out, "Modero is live");
        assert_eq!(n, 0);
    }

    #[test]
    fn canonical_edge_punctuation_is_idempotent() {
        for term in ["C++", "C#", ".NET", "«Rust»"] {
            let c = corrector(&[term]);
            let text = format!("Use ({term}), then {term}.");
            assert_eq!(c.correct(&text), (text.clone(), 0));
            assert_eq!(c.correct(&c.correct(&text).0), (text, 0));
        }
    }

    #[test]
    fn canonical_punctuation_distinguishes_terms_without_inventing_symbols() {
        let c = corrector(&["C++", "C#", ".NET"]);
        let text = "I like C# a lot. Use a net, C or C++.";
        assert_eq!(c.correct(text), (text.into(), 0));
        assert_eq!(
            c.correct("Use (c#), c++ or .net."),
            ("Use (C#), C++ or .NET.".into(), 3)
        );
        let c = corrector(&["C++ SDK", "C# SDK", ".NET Core", "Use .NET"]);
        assert_eq!(
            c.correct("c# sdk, c++ sdk, net core, use net or use .net"),
            ("C# SDK, C++ SDK, net core, use net or Use .NET".into(), 3)
        );
    }

    #[test]
    fn dash_boundaries_allow_correction_but_paths_stay_intact() {
        let c = corrector(&["Modero", "hark-stt"]);
        assert_eq!(
            c.correct("madero—then hark‑stt"),
            ("Modero—then hark-stt".into(), 2)
        );
        let path = "Open madero/docs or madero.example.org";
        assert_eq!(c.correct(path), (path.into(), 0));
    }

    #[test]
    fn punctuated_aliases_survive_both_correction_passes() {
        for (term, alias) in [
            ("C++", "see plus plus"),
            ("C#", "see sharp"),
            (".NET", "dot net"),
        ] {
            let c = with_aliases(&[(term, &[alias])]);
            let text = format!("Use ({alias}), then continue.");
            let expected = format!("Use ({term}), then continue.");
            assert_eq!(c.correct(&text), (expected.clone(), 1));
            assert_eq!(c.correct(&expected), (expected, 0));
        }
    }

    #[test]
    fn canonical_casing_reuses_punctuation_without_overlapping_spans() {
        let c = corrector(&[".NET", "C++"]);
        assert_eq!(c.correct("(.net), c++."), ("(.NET), C++.".into(), 2));
        let c = corrector(&["Foo-", "-Bar"]);
        assert_eq!(c.correct("foo-bar"), ("Foo-Bar".into(), 2));
    }

    #[test]
    fn short_words_are_exact_only() {
        // <= 3 chars: no phonetic path, so near-misses stay put and only
        // the case-insensitive exact hit canonicalizes.
        let c = corrector(&["AWS"]);
        assert_eq!(c.correct("was it aws"), ("was it AWS".to_string(), 1));
        assert_eq!(c.correct("was it not"), ("was it not".to_string(), 0));
    }

    #[test]
    fn words_with_digits_are_exact_only() {
        let c = corrector(&["v2"]);
        assert_eq!(c.correct("ship V2 today"), ("ship v2 today".to_string(), 1));
        // "va" sounds close but digits never match phonetically.
        assert_eq!(c.correct("ship va today"), ("ship va today".to_string(), 0));
    }

    #[test]
    fn multiple_occurrences_all_replaced_and_counted() {
        let c = corrector(&["Modero"]);
        let (out, n) = c.correct("madero, then modero again");
        assert_eq!(out, "Modero, then Modero again");
        assert_eq!(n, 2);
    }

    #[test]
    fn punctuation_around_a_match_survives() {
        let c = corrector(&["Modero"]);
        let (out, n) = c.correct("(madero), right?");
        assert_eq!(out, "(Modero), right?");
        assert_eq!(n, 1);
    }

    #[test]
    fn non_ascii_term_corrects_ascii_misspelling() {
        // Umlauts encode like their base letters, so the phonetic path
        // bridges the accent gap; JW confirms.
        let dm = DoubleMetaphone::default();
        assert_eq!(dm.encode("müller"), dm.encode("muller"));

        let c = corrector(&["Müller"]);
        let (out, n) = c.correct("tell muller");
        assert_eq!(out, "tell Müller");
        assert_eq!(n, 1);
    }

    #[test]
    fn accented_latin_names_accept_ascii_without_overriding_protected_words() {
        let c = corrector(&["Dvořák", "Erdoğan", "Škoda", "Łukasz"]);
        let expected = "Dvořák, Erdoğan, Škoda and Łukasz’s.";
        assert_eq!(
            c.correct("dvorak, erdogan, skoda and lukasz’s."),
            (expected.into(), 4)
        );
        assert_eq!(c.correct(expected), (expected.into(), 0));
        let protected = corrector(&["Dvořák", "Dvorak", "Résumé", "Łód", "Škoda"]);
        let text = "Dvorak resume lod skoda2 skoda/docs Škoda日";
        assert_eq!(protected.correct(text), (text.into(), 0));
        let alias = with_aliases(&[("Composer", &["Dvořák"])]);
        assert_eq!(alias.correct("dvorak"), ("dvorak".into(), 0));
    }

    #[test]
    fn common_short_words_never_rewrite() {
        // Transcripts are full of these; none may ever be touched.
        let c = corrector(&["Modero", "Vossburg", "AWS"]);
        let text = "I was at a mode of work as ever";
        assert_eq!(c.correct(text), (text.to_string(), 0));
    }

    // --- multi-word terms, overlap resolution, replacement ---

    #[test]
    fn hyphen_split_term_matches_hyphenated_transcript_as_a_no_op() {
        let c = corrector(&["hark-stt"]);
        let (out, n) = c.correct("check hark-stt first");
        assert_eq!(out, "check hark-stt first");
        assert_eq!(n, 0);
    }

    #[test]
    fn digit_word_term_matches_spaced_and_hyphenated_forms() {
        let c = corrector(&["nova-3"]);
        assert_eq!(
            c.correct("use nova 3 now"),
            ("use nova-3 now".to_string(), 1)
        );
        assert_eq!(
            c.correct("use Nova-3 now"),
            ("use nova-3 now".to_string(), 1)
        );
        // The digit word is exact-only: "three" never matches "3".
        assert_eq!(
            c.correct("use nova three now"),
            ("use nova three now".to_string(), 0)
        );
    }

    #[test]
    fn overlapping_terms_pick_the_longer() {
        let c = corrector(&["Modero", "Modero Cloud"]);
        let (out, n) = c.correct("open madero cloud today");
        assert_eq!(out, "open Modero Cloud today");
        assert_eq!(n, 1);
        // The shorter term still fires when the longer one does not apply.
        let (out, n) = c.correct("open madero today");
        assert_eq!(out, "open Modero today");
        assert_eq!(n, 1);
    }

    #[test]
    fn multi_word_phonetic_misspelling_is_corrected() {
        let c = corrector(&["Modero Cloud"]);
        let (out, n) = c.correct("open madero clowd today");
        assert_eq!(out, "open Modero Cloud today");
        assert_eq!(n, 1);
    }

    #[test]
    fn punctuation_adjacent_to_a_multi_word_match_survives() {
        let c = corrector(&["hark-stt"]);
        let (out, n) = c.correct("then (hark stt), please");
        assert_eq!(out, "then (hark-stt), please");
        assert_eq!(n, 1);
    }

    #[test]
    fn stray_interior_punctuation_is_absorbed_by_the_replacement() {
        // Both window words match, so the STT-inserted comma between them
        // is part of the misrecognition and goes with it.
        let c = corrector(&["hark-stt"]);
        let (out, n) = c.correct("run hark, stt now");
        assert_eq!(out, "run hark-stt now");
        assert_eq!(n, 1);
    }

    #[test]
    fn replacement_count_sums_across_terms() {
        let c = corrector(&["Modero", "hark-stt", "Vossburg"]);
        let (out, n) = c.correct("vosburg ran hark stt against madero");
        assert_eq!(out, "Vossburg ran hark-stt against Modero");
        assert_eq!(n, 3);
    }

    #[test]
    fn window_never_matches_across_more_tokens_than_the_term_has() {
        // "hark" and "stt" separated by another word must not fuse.
        let c = corrector(&["hark-stt"]);
        let text = "hark and stt";
        assert_eq!(c.correct(text), (text.to_string(), 0));
    }

    #[test]
    fn a_typographic_apostrophe_does_not_take_the_pipeline_down() {
        // The regression, and it was not a rare one: cleanup models write
        // "it’s" with U+2019, rphonetic 4.0.0 indexed it by byte, and the
        // resulting char-boundary panic killed the pipeline worker thread --
        // leaving the app stuck on "Processing…" until it was force-quit.
        // `correct` documents that it never fails; this is that promise.
        let corrector = Corrector::from_terms(&["Hark".to_string()]);
        for text in [
            "it’s fine",
            "don’t worry",
            "we’ve seen it, and that’s that",
            "“quoted” and — dashed",
            "wait… really?",
            "a naïve café façade",
            "日本語 and nova-3 v2",
        ] {
            let (out, _) = corrector.correct(text);
            assert!(!out.is_empty(), "{text:?} produced nothing");
        }
    }

    #[test]
    fn typographic_and_ascii_punctuation_match_identically() {
        // They differ only in how they are rendered. A spellbook that
        // corrected "it's Hark" but not "it’s Hark" would be a coin toss
        // decided by whether cleanup had run yet.
        let corrector = Corrector::from_terms(&["Hark".to_string()]);
        let (ascii, ascii_n) = corrector.correct("it's HARC to me");
        let (typographic, typographic_n) = corrector.correct("it’s HARC to me");
        assert_eq!(ascii_n, typographic_n);
        assert_eq!(ascii.replace('\'', "’"), typographic);
    }
}
