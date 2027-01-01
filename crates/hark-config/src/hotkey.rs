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
    /// Double-tap the chord to record with the keys up; tap it again to stop,
    /// Esc to discard. Holding still works as before. Off by default because
    /// a tap too short to be speech then waits for a possible second one.
    pub hands_free: bool,
    /// Optional shortcut to re-paste the last dictated transcript without
    /// overwriting the user's clipboard.
    ///
    /// - `None` (default / omitted): follows `ptt_key + V` when safe (e.g.
    ///   `LCtrl+LWin+V` for the default `LCtrl+LWin` chord).
    /// - `Some("")`: explicitly disabled (unassigned).
    /// - `Some("...")`: explicit custom chord, independent of `ptt_key`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste_last_key: Option<String>,
    /// Hold to say what to do with the selected text. Omitted or blank means
    /// off: an edit sends the selection to the cleanup provider, so nobody
    /// gets the shortcut without asking for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_key: Option<String>,
}

impl Hotkey {
    /// The automatic paste-last chord derived from `ptt_key` (`ptt_key + V`).
    /// Unassigned if V cannot be appended safely on this platform.
    pub fn default_paste_last_key(&self) -> Option<String> {
        let ptt = hark_hotkey::PttChord::parse(&self.ptt_key).ok()?;
        ptt.automatic_paste_last().map(|chord| chord.to_string())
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

    /// The configured edit shortcut, or `None` when it is off.
    pub fn effective_edit_key(&self) -> Option<&str> {
        self.edit_key
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
    }
}

impl Default for Hotkey {
    fn default() -> Self {
        Hotkey {
            ptt_key: "LCtrl+LWin".to_string(),
            swallow_lock_keys: true,
            hands_free: false,
            paste_last_key: None,
            edit_key: None,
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
    fn hands_free_is_opt_in_and_round_trips() {
        assert!(!Settings::from_toml("").unwrap().hotkey.hands_free);
        let on = Settings::from_toml("[hotkey]\nhands_free = true").unwrap();
        assert!(on.hotkey.hands_free);
        assert_eq!(on.hotkey.ptt_key, Hotkey::default().ptt_key);
        let reloaded = Settings::from_toml(&on.to_toml().unwrap()).unwrap();
        assert!(reloaded.hotkey.hands_free);
    }

    fn edit_chord(hotkey: &str) -> Result<Option<String>, ConfigError> {
        let settings = Settings::from_toml(&format!("[hotkey]\n{hotkey}"))?;
        let chord = settings.effective_edit_chord()?;
        Ok(chord.map(|chord| chord.to_string()))
    }

    #[test]
    fn editing_by_voice_is_off_until_a_shortcut_is_set() {
        assert_eq!(edit_chord("").unwrap(), None);
        assert_eq!(edit_chord("edit_key = \" \"").unwrap(), None);
        assert!(!Settings::default().to_toml().unwrap().contains("edit_key"));

        let on = Settings::from_toml("[hotkey]\nedit_key = \" LCtrl+F9 \"").unwrap();
        let reloaded = Settings::from_toml(&on.to_toml().unwrap()).unwrap();
        let chord = reloaded.effective_edit_chord().unwrap().unwrap();
        assert_eq!(chord.to_string(), "LCtrl+F9");
    }

    #[test]
    fn an_edit_shortcut_that_cannot_work_is_refused() {
        for hotkey in [
            "edit_key = \"Banana\"",
            // Would replace the selection before Hark reads it.
            "edit_key = \"LCtrl+E\"",
            "edit_key = \"RCtrl\"",
            // The same keys as, part of, or more than another shortcut.
            "edit_key = \"LWin+LCtrl\"",
            "edit_key = \"LCtrl+LWin+F9\"",
            "edit_key = \"F9\"\npaste_last_key = \"LAlt+F9\"",
            "edit_key = \"F9\"\n[meeting]\ntoggle_key = \"LCtrl+F9\"",
        ] {
            let refused = edit_chord(hotkey);
            assert!(matches!(refused, Err(ConfigError::Invalid(_))), "{hotkey}");
        }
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
            cfg!(any(windows, target_os = "macos")).then_some("LCtrl+F12+V")
        );
    }

    #[test]
    fn pass_through_paste_requires_an_explicit_binding() {
        for raw in [
            "F13",
            "LShift+F12",
            if cfg!(target_os = "macos") {
                "LWin+F12"
            } else {
                "LCtrl+F12"
            },
        ] {
            let mut hotkey = Hotkey {
                ptt_key: raw.into(),
                ..Hotkey::default()
            };
            let explicit = format!("{raw}+V");
            assert_eq!(
                hotkey.effective_paste_last_key(),
                cfg!(windows).then(|| explicit.clone())
            );
            hotkey.paste_last_key = Some(explicit.clone());
            assert_eq!(hotkey.effective_paste_last_key(), Some(explicit));
        }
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
