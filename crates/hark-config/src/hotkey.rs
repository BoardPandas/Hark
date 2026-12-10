use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkey {
    /// "+"-separated chord; hold ALL keys to record, release any to stop.
    /// Parsed by `hark-hotkey` at startup (unknown names error there).
    pub ptt_key: String,
    /// Stop Caps/Scroll Lock toggling when the lock key is pressed as part of
    /// the chord. Turning this off restores the observe-only hook exactly, and
    /// exists because none of the suppression can be verified without real
    /// Windows hardware — a config line beats waiting for a build.
    pub swallow_lock_keys: bool,
    /// Optional shortcut to re-paste the last dictated transcript without
    /// overwriting the user's clipboard.
    ///
    /// - `None` (default / omitted): follows `ptt_key + V` automatically (e.g.
    ///   `LCtrl+LWin+V` for the default `LCtrl+LWin` chord).
    /// - `Some("")`: explicitly disabled (unassigned).
    /// - `Some("...")`: explicit custom chord, independent of `ptt_key`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste_last_key: Option<String>,
}

impl Hotkey {
    /// The automatic paste-last chord derived from `ptt_key` (`ptt_key + V`).
    /// Returns `None` if `ptt_key` cannot parse, already contains `V`, already
    /// has 4 keys, or would form bare system paste (`Ctrl+V` / `Command+V`).
    pub fn default_paste_last_key(&self) -> Option<String> {
        let ptt = hark_hotkey::PttChord::parse(&self.ptt_key).ok()?;
        let derived = ptt.with_key(hark_hotkey::PttKeyCode::V)?;
        if derived.is_bare_system_paste() {
            return None;
        }
        Some(derived.to_string())
    }

    /// Resolved paste-last chord string, or `None` when disabled or not
    /// auto-derivable from `ptt_key`.
    pub fn effective_paste_last_key(&self) -> Option<String> {
        match &self.paste_last_key {
            Some(s) => {
                let trimmed = s.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            }
            None => self.default_paste_last_key(),
        }
    }
}

impl Default for Hotkey {
    fn default() -> Self {
        Hotkey {
            // Confirmed with the user 2026-07-16: chord, not a single key.
            ptt_key: "LCtrl+LWin".to_string(),
            swallow_lock_keys: true,
            paste_last_key: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{ConfigError, Hotkey, Settings};

    #[test]
    fn empty_ptt_key_is_invalid() {
        let err = Settings::from_toml("[hotkey]\nptt_key = \"  \"")
            .expect_err("blank chord must be rejected");
        assert!(matches!(err, ConfigError::Invalid(_)));
    }

    #[test]
    fn paste_last_defaults_to_ptt_plus_v_and_tracks_custom_ptt() {
        let default = Hotkey::default();
        assert_eq!(
            default.effective_paste_last_key().as_deref(),
            Some("LCtrl+LWin+V")
        );

        let custom_ptt = Settings::from_toml("[hotkey]\nptt_key = \"LCtrl+F12\"").unwrap();
        assert_eq!(custom_ptt.hotkey.paste_last_key, None);
        assert_eq!(
            custom_ptt.hotkey.effective_paste_last_key().as_deref(),
            Some("LCtrl+F12+V")
        );
    }

    #[test]
    fn paste_last_supports_explicit_custom_and_explicit_disable() {
        let custom = Settings::from_toml("[hotkey]\npaste_last_key = \"LAlt+V\"").unwrap();
        assert_eq!(
            custom.hotkey.effective_paste_last_key().as_deref(),
            Some("LAlt+V")
        );

        let disabled = Settings::from_toml("[hotkey]\npaste_last_key = \"\"").unwrap();
        assert_eq!(disabled.hotkey.paste_last_key.as_deref(), Some(""));
        assert_eq!(disabled.hotkey.effective_paste_last_key(), None);
        // Round-trips the explicit disable so it does not snap back to auto.
        let serialized = disabled.to_toml().unwrap();
        let reloaded = Settings::from_toml(&serialized).unwrap();
        assert_eq!(reloaded.hotkey.effective_paste_last_key(), None);
    }

    #[test]
    fn paste_last_validation_allows_ptt_superset_and_rejects_equality_or_subset() {
        assert!(Settings::from_toml(
            "[hotkey]\nptt_key = \"LCtrl+LWin\"\npaste_last_key = \"LCtrl+LWin+V\""
        )
        .is_ok());

        let same = Settings::from_toml(
            "[hotkey]\nptt_key = \"LCtrl+LWin\"\npaste_last_key = \"LWin+LCtrl\"",
        );
        assert!(matches!(same, Err(ConfigError::Invalid(_))));

        let subset = Settings::from_toml(
            "[hotkey]\nptt_key = \"LCtrl+LWin+F12\"\npaste_last_key = \"LCtrl+LWin\"",
        );
        assert!(matches!(subset, Err(ConfigError::Invalid(_))));

        let meeting_conflict = Settings::from_toml(
            "[hotkey]\nptt_key = \"LCtrl+LWin\"\npaste_last_key = \"LCtrl+F11\"\n[meeting]\ntoggle_key = \"LCtrl+F11\"",
        );
        assert!(matches!(meeting_conflict, Err(ConfigError::Invalid(_))));
    }

    #[test]
    fn auto_paste_last_disables_gracefully_when_ptt_cannot_append_v_or_meeting_conflicts() {
        // 4-key PTT cannot add a 5th key; loads without failing.
        let four = Settings::from_toml("[hotkey]\nptt_key = \"LCtrl+LWin+LAlt+F12\"").unwrap();
        assert_eq!(four.hotkey.effective_paste_last_key(), None);
        assert_eq!(four.effective_paste_last_chord().unwrap(), None);

        // Pre-existing meeting shortcut conflicting with auto ptt+V stays valid on upgrade.
        let upgrade = Settings::from_toml(
            "[hotkey]\nptt_key = \"LCtrl+LWin\"\n[meeting]\ntoggle_key = \"LWin+V\"",
        )
        .unwrap();
        assert_eq!(upgrade.effective_paste_last_chord().unwrap(), None);
    }
}
