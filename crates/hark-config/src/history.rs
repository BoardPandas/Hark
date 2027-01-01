use serde::{Deserialize, Serialize};

/// The `[history]` section: local capture + retention. Content capture and
/// numeric stats are deliberately independent: with `capture = false` no
/// dictation text is persisted, but the counters in the stats row still
/// tick (they carry no content).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    /// `false`: no dictation content is stored; counters still tick.
    pub capture: bool,
    /// Keep at most this many newest entries (>= 1).
    pub max_entries: u32,
    /// Delete entries older than this many days (>= 1).
    pub max_age_days: u32,
    /// Opt-in: send recent dictations to the text provider at most once a day
    /// to find names and terms it got wrong. The only setting that lets stored
    /// history leave this device.
    pub suggest_terms: bool,
}

impl History {
    /// Suggestions are drawn from stored text, so they need capture as well.
    pub fn suggests_terms(&self) -> bool {
        self.capture && self.suggest_terms
    }
}

impl Default for History {
    fn default() -> Self {
        History {
            // Whichever cap is reached first triggers pruning.
            capture: true,
            max_entries: 1_000,
            max_age_days: 90,
            suggest_terms: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{ConfigError, Settings};

    #[test]
    fn history_defaults_match_the_confirmed_retention() {
        let s = Settings::from_toml("").expect("empty TOML parses");
        assert!(s.history.capture);
        assert_eq!(s.history.max_entries, 1_000);
        assert_eq!(s.history.max_age_days, 90);
    }

    #[test]
    fn sending_history_for_suggestions_is_opt_in_and_needs_capture() {
        let s = Settings::from_toml("[history]\nmax_entries = 50").unwrap();
        assert!(!s.history.suggest_terms && !s.history.suggests_terms());
        let on = Settings::from_toml("[history]\nsuggest_terms = true").unwrap();
        assert!(on.history.suggests_terms());
        assert_eq!(Settings::from_toml(&on.to_toml().unwrap()).unwrap(), on);
        let off = Settings::from_toml("[history]\ncapture = false\nsuggest_terms = true").unwrap();
        assert!(!off.history.suggests_terms());
    }

    #[test]
    fn history_section_parses_and_zero_caps_are_rejected() {
        let s =
            Settings::from_toml("[history]\ncapture = false\nmax_entries = 50\nmax_age_days = 7")
                .expect("history section parses");
        assert!(!s.history.capture);
        assert_eq!(s.history.max_entries, 50);
        assert_eq!(s.history.max_age_days, 7);

        for bad in ["[history]\nmax_entries = 0", "[history]\nmax_age_days = 0"] {
            let err = Settings::from_toml(bad).expect_err("zero caps must be rejected");
            assert!(matches!(err, ConfigError::Invalid(_)), "{bad}");
        }
    }
}
