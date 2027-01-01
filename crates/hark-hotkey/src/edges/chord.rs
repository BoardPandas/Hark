use crate::capture::Rejected;
use crate::keycode::{parse_key, KeyClass, PttKeyCode};
use std::fmt;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ChordParseError {
    #[error("push-to-talk chord is empty")]
    Empty,
    #[error(
        "unknown key name \"{0}\" (modifiers LCtrl/RCtrl/LShift/RShift/LAlt/RAlt/\
         LWin/RWin, F1..F24, letters, digits, arrows, the navigation and numpad \
         blocks, punctuation, and the lock keys)"
    )]
    UnknownKey(String),
    #[error("chord has {0} keys; at most 4 are supported")]
    TooManyKeys(usize),
}

/// The configured push-to-talk chord: 1..=4 distinct keys, all of which must
/// be held simultaneously.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PttChord {
    pub(super) keys: Vec<PttKeyCode>,
}

impl PttChord {
    /// Parse a config string like "LCtrl+LWin" or "F13". Case-insensitive,
    /// whitespace-tolerant, duplicates collapsed.
    pub fn parse(text: &str) -> Result<PttChord, ChordParseError> {
        let mut keys = Vec::new();
        for part in text.split('+') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let key =
                parse_key(part).ok_or_else(|| ChordParseError::UnknownKey(part.to_string()))?;
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        if keys.is_empty() {
            return Err(ChordParseError::Empty);
        }
        if keys.len() > 4 {
            return Err(ChordParseError::TooManyKeys(keys.len()));
        }
        Ok(PttChord { keys })
    }

    /// Build a chord straight from captured keys. The caller guarantees the
    /// slice is 1..=4 distinct keys (the key-capture UI enforces both via
    /// `CaptureBuffer`); this constructor does not re-validate.
    pub fn from_keys(keys: Vec<PttKeyCode>) -> PttChord {
        PttChord { keys }
    }

    pub fn keys(&self) -> &[PttKeyCode] {
        &self.keys
    }

    /// Return a new chord with `key` appended, if it is not already present
    /// and the resulting chord stays within the 4-key maximum.
    pub fn with_key(&self, key: PttKeyCode) -> Option<PttChord> {
        if self.keys.contains(&key) || self.keys.len() >= 4 {
            return None;
        }
        let mut keys = self.keys.clone();
        keys.push(key);
        Some(PttChord { keys })
    }

    /// Whether either chord can engage while pressing the other. Trackers
    /// ignore unrelated keys, so equality and subset/superset both conflict.
    pub fn conflicts_with(&self, other: &Self) -> bool {
        self.keys.iter().all(|key| other.keys.contains(key))
            || other.keys.iter().all(|key| self.keys.contains(key))
    }

    /// Whether `self` (as a paste-last shortcut) conflicts with push-to-talk.
    ///
    /// Equality and subsets of `ptt` conflict (pressing push-to-talk would
    /// always trigger paste-last instead). A strict *superset* of `ptt` (such
    /// as `LCtrl+LWin+V` over `LCtrl+LWin`) is explicitly allowed: pressing the
    /// extra key cancels the in-progress push-to-talk hold and triggers
    /// paste-last once every key is released.
    pub fn conflicts_as_paste_last(&self, ptt: &Self) -> bool {
        self.keys.iter().all(|key| ptt.keys.contains(key))
    }

    /// Whether this chord is bare system paste (`Ctrl+V` on Windows/Linux,
    /// `Command+V` on macOS) with no extra modifier/key.
    pub fn is_bare_system_paste(&self) -> bool {
        self.keys.len() == 2 && self.has_paste_modifier() && self.keys.contains(&PttKeyCode::V)
    }

    /// An automatic assignment must not let the physical V type a letter
    /// or paste the clipboard before Hark sends the last transcript.
    pub fn automatic_paste_last(&self) -> Option<Self> {
        let paste = self.with_key(PttKeyCode::V)?;
        (paste.paste_last_rejection().is_none() && !paste.paste_last_passes_input())
            .then_some(paste)
    }

    /// Explicit assignments remain available with an advisory in Settings.
    pub fn paste_last_passes_input(&self) -> bool {
        !cfg!(windows) && self.unmasked_v(cfg!(target_os = "macos"))
    }

    fn unmasked_v(&self, mac: bool) -> bool {
        use PttKeyCode::*;
        if !self.keys.contains(&V) {
            return false;
        }
        // Extra letters, locks and F-keys do not qualify V in an editor.
        // Shift still types (or pastes), and Option/AltGr can produce text.
        // Keep the shipped Control + Command / Ctrl + Super combinations.
        let ctrl = self.keys.iter().any(|k| matches!(k, LCtrl | RCtrl));
        if mac {
            !ctrl
        } else {
            let super_key = self.keys.iter().any(|k| matches!(k, LWin | RWin));
            !super_key && (ctrl || !self.keys.contains(&LAlt))
        }
    }

    pub(crate) fn platform_rejection(&self) -> Option<Rejected> {
        #[cfg(target_os = "macos")]
        {
            self.mac_rejection()
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    #[cfg(any(target_os = "macos", test))]
    fn mac_rejection(&self) -> Option<Rejected> {
        self.keys
            .iter()
            .copied()
            .find(|key| crate::mac_keycode::to_code(*key).is_none())
            .map(Rejected::UnsupportedOnMac)
    }

    fn has_paste_modifier(&self) -> bool {
        self.keys.iter().any(|k| {
            if cfg!(target_os = "macos") {
                matches!(k, PttKeyCode::LWin | PttKeyCode::RWin)
            } else {
                matches!(k, PttKeyCode::LCtrl | PttKeyCode::RCtrl)
            }
        })
    }

    /// Whether a paste-last chord is safe to bind.
    ///
    /// Differs from [`Self::rejection`] in two deliberate ways:
    /// - 3+ key chords that include `Ctrl+V` / `Command+V` (such as the
    ///   default `LCtrl+LWin+V`) are allowed because paste-last fires only
    ///   after all keys are released and Hark ignores its own injected `Ctrl+V`.
    ///   Bare `Ctrl+V` / `Command+V` is still refused so system paste stays
    ///   intact.
    /// - A dedicated key (F-key or lock key) combined with a letter (such as
    ///   `F13+V`) may be set explicitly. See [`Self::automatic_paste_last`]
    ///   for the stricter rules applied to defaults.
    pub fn paste_last_rejection(&self) -> Option<Rejected> {
        if let Some(reason) = self.platform_rejection() {
            return Some(reason);
        }
        if let [only] = self.keys[..] {
            if only.is_modifier() {
                return Some(Rejected::LoneModifier(only));
            }
        }
        if self.is_bare_system_paste() {
            return Some(Rejected::CollidesWithInjection);
        }
        if self
            .keys
            .iter()
            .any(|k| k.is_command_modifier() || matches!(k.class(), KeyClass::Dedicated))
        {
            return None;
        }
        self.typing_or_navigation_rejection()
    }

    /// Why this chord cannot be bound, if it cannot.
    ///
    /// Policy, not syntax: [`Self::parse`] stays a pure syntax check, so a
    /// hand-edited config can never hard-fail startup and leave the user with
    /// no push-to-talk at all. The recorder refuses these outright; the typed
    /// field warns and lets the user proceed.
    ///
    /// The principle: refuse chords that occur as a byproduct of ordinary
    /// writing, allow chords that only ever happen on purpose. Ctrl, Alt and
    /// Win are command modifiers — nobody holds them while writing prose — so
    /// they lift a chord clear of typing. Shift does not, and that is the
    /// subtle one: Shift+A is a capital A, Shift+Left selects a character,
    /// Shift+Enter is a soft line break in every chat box. A chord qualified
    /// only by Shift fires while the user is simply writing.
    pub fn rejection(&self) -> Option<Rejected> {
        if let Some(reason) = self.platform_rejection() {
            return Some(reason);
        }
        if let [only] = self.keys[..] {
            if only.is_modifier() {
                return Some(Rejected::LoneModifier(only));
            }
        }
        // A chord built on Hark's own Ctrl+V (Command+V on macOS) fights the paste.
        if self.has_paste_modifier() && self.keys.contains(&PttKeyCode::V) {
            return Some(Rejected::CollidesWithInjection);
        }
        if self.keys.iter().any(|k| k.is_command_modifier()) {
            return None;
        }
        self.typing_or_navigation_rejection()
    }

    /// Why this chord cannot start an edit of the selected text, if it cannot.
    ///
    /// Hark observes keys and never swallows them, so the focused app sees
    /// every key of this chord while the text is still selected. A letter
    /// would replace the selection and an arrow would drop it, whatever
    /// modifiers go with them, so only keys that do neither are left.
    pub fn edit_rejection(&self) -> Option<Rejected> {
        if let Some(reason) = self.platform_rejection() {
            return Some(reason);
        }
        if let [only] = self.keys[..] {
            if only.is_modifier() {
                return Some(Rejected::LoneModifier(only));
            }
        }
        self.keys
            .iter()
            .find(|k| matches!(k.class(), KeyClass::Typing | KeyClass::Navigation))
            .map(|&key| Rejected::LosesTheSelection(key))
    }

    fn typing_or_navigation_rejection(&self) -> Option<Rejected> {
        // No command modifier, so Shift is the only modifier that can be here,
        // which is why it is the only one worth naming in the message.
        let with_shift = self.keys.iter().any(|k| k.is_modifier());
        if let Some(&key) = self
            .keys
            .iter()
            .find(|k| matches!(k.class(), KeyClass::Typing))
        {
            return Some(Rejected::TypesText { key, with_shift });
        }
        if let Some(&key) = self
            .keys
            .iter()
            .find(|k| matches!(k.class(), KeyClass::Navigation))
        {
            return Some(Rejected::MovesTheCaret { key, with_shift });
        }
        None
    }

    /// "Left Ctrl + F12" — the form the settings page and the onboarding card
    /// show. `Display` stays the config form ("LCtrl+F12").
    pub fn pretty(&self) -> String {
        self.keys
            .iter()
            .map(|k| k.label())
            .collect::<Vec<_>>()
            .join(" + ")
    }
}

/// Human-readable rendering of a configured chord string, falling back to the
/// raw text when it does not parse (a hand-edited config.toml). Shared by
/// every place that shows the user their shortcut.
pub fn pretty_chord(text: &str) -> String {
    match PttChord::parse(text) {
        Ok(chord) => chord.pretty(),
        Err(_) => text.to_string(),
    }
}

impl fmt::Display for PttChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, k) in self.keys.iter().enumerate() {
            if i > 0 {
                write!(f, "+")?;
            }
            write!(f, "{k}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edges::tests::chord;

    #[test]
    fn parse_default_chord() {
        let c = chord("LCtrl+LWin");
        assert_eq!(c.keys(), &[PttKeyCode::LCtrl, PttKeyCode::LWin]);
        assert_eq!(c.to_string(), "LCtrl+LWin");
    }

    #[test]
    fn parse_is_case_insensitive_and_whitespace_tolerant() {
        assert_eq!(chord(" lctrl + lwin "), chord("LCtrl+LWin"));
        assert_eq!(chord("F13").keys(), &[PttKeyCode::F13]);
    }

    #[test]
    fn parse_rejects_unknown_and_empty() {
        assert_eq!(
            PttChord::parse("LCtrl+Banana").unwrap_err(),
            ChordParseError::UnknownKey("Banana".to_string())
        );
        assert_eq!(PttChord::parse("").unwrap_err(), ChordParseError::Empty);
        assert_eq!(PttChord::parse(" + ").unwrap_err(), ChordParseError::Empty);
    }

    #[test]
    fn parse_dedupes_and_caps_length() {
        assert_eq!(chord("LCtrl+LCtrl+LWin"), chord("LCtrl+LWin"));
        assert!(matches!(
            PttChord::parse("LCtrl+RCtrl+LShift+RShift+LAlt").unwrap_err(),
            ChordParseError::TooManyKeys(5)
        ));
    }

    #[test]
    fn shift_does_not_qualify_a_typing_chord() {
        assert!(matches!(
            chord("LShift+A").rejection(),
            Some(Rejected::TypesText {
                key: PttKeyCode::A,
                with_shift: true
            })
        ));
        assert!(matches!(
            chord("RShift+Enter").rejection(),
            Some(Rejected::TypesText {
                with_shift: true,
                ..
            })
        ));
        assert!(matches!(
            chord("LShift+Left").rejection(),
            Some(Rejected::MovesTheCaret {
                with_shift: true,
                ..
            })
        ));
        // ...but Shift with a key nothing competes for is not typing.
        assert_eq!(chord("LShift+F5").rejection(), None);
        assert_eq!(chord("LShift+RShift").rejection(), None);
    }

    #[test]
    fn a_command_modifier_makes_any_key_bindable() {
        for text in ["LCtrl+A", "RAlt+Space", "LWin+Left", "LCtrl+LShift+Numpad4"] {
            assert_eq!(chord(text).rejection(), None, "{text} should be allowed");
        }
    }

    #[test]
    fn bare_typing_and_navigation_keys_are_refused() {
        for text in ["A", "Space", "Enter", "Tab", "Semicolon", "Numpad4", "5"] {
            assert!(
                matches!(chord(text).rejection(), Some(Rejected::TypesText { .. })),
                "{text} should be refused as typing"
            );
        }
        for text in ["Left", "Home", "PageDown", "Insert"] {
            assert!(
                matches!(
                    chord(text).rejection(),
                    Some(Rejected::MovesTheCaret { .. })
                ),
                "{text} should be refused as navigation"
            );
        }
        // Keys nothing competes for are bindable alone.
        for text in ["F13", "NumLock"] {
            assert_eq!(chord(text).rejection(), None, "{text} should be allowed");
        }
        for text in ["CapsLock", "ScrollLock"] {
            let chord = chord(text);
            let expected =
                cfg!(target_os = "macos").then(|| Rejected::UnsupportedOnMac(chord.keys()[0]));
            assert_eq!(chord.rejection(), expected);
            assert_eq!(chord.paste_last_rejection(), expected);
        }
    }

    #[test]
    fn mac_settings_use_the_hooks_quartz_mapping_even_inside_a_chord() {
        for key in crate::ALL_KEYS {
            let chord = PttChord::from_keys(vec![PttKeyCode::LCtrl, key]);
            let expected = crate::mac_keycode::to_code(key)
                .is_none()
                .then_some(Rejected::UnsupportedOnMac(key));
            assert_eq!(chord.mac_rejection(), expected);
        }
        let msg = chord("LCtrl+CapsLock").mac_rejection().unwrap().message();
        assert!(msg.contains("Caps Lock") && msg.contains("cannot") && msg.contains("macOS"));
    }

    #[test]
    fn automatic_v_accounts_for_the_focused_editors_modifiers() {
        for mac in [true, false] {
            for raw in ["F13+V", "LShift+F12+V", "RAlt+V"] {
                assert!(chord(raw).unmasked_v(mac), "{raw}");
            }
            assert!(!chord("LCtrl+LWin+V").unmasked_v(mac));
            assert!(!chord("F13").unmasked_v(mac));
        }
        for raw in ["LCtrl+F12+V", "RCtrl+LShift+V", "RCtrl+LCtrl+V"] {
            assert!(chord(raw).unmasked_v(false), "{raw}");
        }
        for raw in ["LWin+F12+V", "RWin+LShift+V", "LOption+F13+V"] {
            assert!(chord(raw).unmasked_v(true), "{raw}");
        }
        assert_eq!(
            chord("F13").automatic_paste_last(),
            cfg!(windows).then(|| chord("F13+V"))
        );
        assert_eq!(
            chord("LCtrl+LWin").automatic_paste_last(),
            Some(chord("LCtrl+LWin+V"))
        );
        assert_eq!(chord("LCtrl+LWin+V").automatic_paste_last(), None);
    }

    /// Push-to-talk on Hark's own paste chord would fight the paste.
    #[test]
    fn platform_paste_chord_collides_with_harks_own_paste() {
        let left = if cfg!(target_os = "macos") {
            "LWin+V"
        } else {
            "LCtrl+V"
        };
        let right = if cfg!(target_os = "macos") {
            "RWin+LShift+V"
        } else {
            "RCtrl+LShift+V"
        };
        assert_eq!(
            chord(left).rejection(),
            Some(Rejected::CollidesWithInjection)
        );
        assert_eq!(
            chord(right).rejection(),
            Some(Rejected::CollidesWithInjection)
        );
        // Alt alone with V does not trigger system paste.
        assert_eq!(chord("LAlt+V").rejection(), None);
    }

    #[test]
    fn the_shipped_defaults_and_existing_configs_stay_valid() {
        for text in [
            "LCtrl+LWin",
            "LCtrl+F12",
            "LWin+LCtrl+LShift",
            "RCtrl",
            "F13",
        ] {
            let c = chord(text);
            // Round-trips through the config form...
            assert_eq!(PttChord::parse(&c.to_string()).unwrap(), c, "{text}");
            // ...and only the lone modifier is refused.
            let expected = if text == "RCtrl" {
                Some(Rejected::LoneModifier(PttKeyCode::RCtrl))
            } else {
                None
            };
            assert_eq!(c.rejection(), expected, "{text}");
        }
    }

    #[test]
    fn an_edit_chord_holds_no_key_that_could_touch_the_selection() {
        for text in ["F9", "LCtrl+F9", "LCtrl+LAlt", "LAlt+LShift+F2"] {
            assert_eq!(chord(text).edit_rejection(), None, "{text}");
        }
        for (text, key) in [
            ("LCtrl+E", PttKeyCode::E),
            ("LCtrl+LAlt+Space", PttKeyCode::Space),
            ("F9+Delete", PttKeyCode::Delete),
            ("LCtrl+Left", PttKeyCode::Left),
        ] {
            let rejection = chord(text).edit_rejection();
            assert_eq!(rejection, Some(Rejected::LosesTheSelection(key)), "{text}");
            assert!(rejection.unwrap().message().contains(key.label()));
        }
        assert_eq!(
            chord("RCtrl").edit_rejection(),
            Some(Rejected::LoneModifier(PttKeyCode::RCtrl))
        );
    }

    #[test]
    fn paste_last_rejects_a_lone_modifier_and_ordinary_typing_or_navigation() {
        assert_eq!(
            chord("RCtrl").paste_last_rejection(),
            Some(Rejected::LoneModifier(PttKeyCode::RCtrl))
        );
        assert_eq!(
            chord("LShift+A").paste_last_rejection(),
            Some(Rejected::TypesText {
                key: PttKeyCode::A,
                with_shift: true
            })
        );
        assert_eq!(
            chord("Left").paste_last_rejection(),
            Some(Rejected::MovesTheCaret {
                key: PttKeyCode::Left,
                with_shift: false
            })
        );
    }

    #[test]
    fn paste_last_allows_ptt_plus_v_superset_and_refuses_bare_system_paste() {
        let ptt = chord("LCtrl+LWin");
        let paste = ptt.with_key(PttKeyCode::V).unwrap();
        assert_eq!(paste.to_string(), "LCtrl+LWin+V");
        assert!(!paste.conflicts_as_paste_last(&ptt));
        assert_eq!(paste.paste_last_rejection(), None);

        // Equality and subsets still conflict.
        assert!(ptt.conflicts_as_paste_last(&ptt));
        assert!(chord("LCtrl").conflicts_as_paste_last(&ptt));

        // Bare system paste is still refused.
        let bare = if cfg!(target_os = "macos") {
            chord("LWin+V")
        } else {
            chord("LCtrl+V")
        };
        assert!(bare.is_bare_system_paste());
        assert_eq!(
            bare.paste_last_rejection(),
            Some(Rejected::CollidesWithInjection)
        );

        // Dedicated key + V (e.g. F13 push-to-talk + V) is allowed.
        let f13_v = chord("F13").with_key(PttKeyCode::V).unwrap();
        assert_eq!(f13_v.paste_last_rejection(), None);

        // 4-key PTT or PTT already containing V cannot append V.
        assert_eq!(chord("LCtrl+LWin+LAlt+F12").with_key(PttKeyCode::V), None);
        assert_eq!(chord("LAlt+V").with_key(PttKeyCode::V), None);
    }
}
