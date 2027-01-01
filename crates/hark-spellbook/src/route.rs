//! Where a misheard pair belongs in the Spellbook (July plan, section 3). Pure.
//!
//! Answered with the real [`Corrector`], never with a second opinion about what
//! sounds alike: a proposal is only worth making if accepting it changes what
//! the next dictation types.

use crate::{known, tokenize, Corrector};

/// What it takes for `heard` to come out as `term`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// The current Spellbook already does it.
    Corrected,
    /// The term alone is enough: it is matched by sound or by spelling.
    Term,
    /// Out of reach by sound, so the term needs `heard` as an alias.
    Alias,
}

/// Route the pair against `entries`, in the `(term, aliases)` shape
/// [`Corrector::new`] takes.
pub fn route(entries: &[(String, Vec<String>)], heard: &str, term: &str) -> Route {
    let fixes =
        |entries: &[(String, Vec<String>)]| Corrector::new(entries).correct(heard).0 == term;
    if fixes(entries) {
        return Route::Corrected;
    }
    let mut with_term = entries.to_vec();
    with_term.push((term.to_string(), Vec::new()));
    if fixes(&with_term) {
        Route::Term
    } else {
        Route::Alias
    }
}

/// How often `heard` occurs in `text`, as whole words in any case: exactly the
/// places an alias for it would change.
pub fn occurrences(text: &str, heard: &str) -> usize {
    // The target can never equal the text it replaces, so every match counts.
    let alias = ("\u{fffc}".to_string(), vec![heard.to_string()]);
    Corrector::new(&[alias]).correct(text).1
}

/// True when `phrase` is made only of ordinary English words of four letters or
/// more. An alias for it would also change the times those words were meant.
pub fn is_ordinary_english(phrase: &str) -> bool {
    let words = tokenize::tokenize(phrase);
    !words.is_empty() && words.iter().all(|word| known::is_english(word.stem()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(entries: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        entries
            .iter()
            .map(|(term, aliases)| {
                (
                    term.to_string(),
                    aliases.iter().map(|a| a.to_string()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn a_split_proper_noun_needs_an_alias_and_is_noise_once_it_has_one() {
        assert_eq!(route(&[], "Al Drazi", "Eldrazi"), Route::Alias);
        // The term alone does not reach it.
        let bare = book(&[("Eldrazi", &[])]);
        assert_eq!(route(&bare, "Al Drazi", "Eldrazi"), Route::Alias);
        let aliased = book(&[("Eldrazi", &["al drazi"])]);
        assert_eq!(route(&aliased, "Al Drazi", "Eldrazi"), Route::Corrected);
    }

    #[test]
    fn a_same_sound_misspelling_needs_only_the_term() {
        assert_eq!(route(&[], "madero", "Modero"), Route::Term);
        assert_eq!(route(&[], "github", "GitHub"), Route::Term);
        let has_it = book(&[("Modero", &[])]);
        assert_eq!(route(&has_it, "madero", "Modero"), Route::Corrected);
    }

    #[test]
    fn a_real_word_is_never_reached_by_sound_so_it_routes_to_an_alias() {
        assert_eq!(route(&[], "there", "their"), Route::Alias);
        assert_eq!(route(&[], "cloud", "Claude"), Route::Alias);
        assert!(is_ordinary_english("there") && is_ordinary_english("Cloud"));
    }

    #[test]
    fn a_pair_the_spellbook_sends_elsewhere_is_not_already_corrected() {
        let other = book(&[("Madeira", &["madero"])]);
        assert_eq!(route(&other, "madero", "Modero"), Route::Alias);
    }

    #[test]
    fn accepting_a_route_is_what_makes_the_pair_corrected() {
        for (heard, term) in [
            ("Al Drazi", "Eldrazi"),
            ("madero", "Modero"),
            ("cloud code", "Claude Code"),
            ("see sharp", "C#"),
        ] {
            let aliases = match route(&[], heard, term) {
                Route::Alias => vec![heard.to_string()],
                _ => Vec::new(),
            };
            let accepted = [(term.to_string(), aliases)];
            assert_eq!(route(&accepted, heard, term), Route::Corrected, "{term}");
        }
    }

    #[test]
    fn occurrences_are_whole_words_in_any_case() {
        let text = "Al Drazi, then al drazi's turn. Drazi al. AL DRAZI!";
        assert_eq!(occurrences(text, "al drazi"), 2);
        assert_eq!(occurrences("supportive support", "support"), 1);
        assert_eq!(occurrences("anything", ""), 0);
    }

    #[test]
    fn only_all_ordinary_phrases_are_flagged() {
        assert!(is_ordinary_english("cloud code"));
        for phrase in ["Al Drazi", "the cloud", "Modero", "", "..."] {
            assert!(!is_ordinary_english(phrase), "{phrase}");
        }
    }
}
