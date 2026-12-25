//! First-run state: progress follows actual provider/model readiness. Which
//! engine is set up is read from the draft's mode, never stored here, so the
//! Speech to text card's toggle and callout can change it during Configure.

use hark_config::{LocalMode, Settings, VoiceName};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Choose,
    Configure,
    Permissions,
    Try,
}

pub struct GetStarted {
    pub active: bool,
    pub dismissed: bool,
    pub step: Step,
    /// The on-device choice temporarily forces Verbatim. Keep the user's
    /// actual cloud choice across Back, including repeated local selections.
    cloud_voice: Option<VoiceName>,
}

impl GetStarted {
    pub fn new(active: bool) -> Self {
        Self {
            active,
            dismissed: false,
            step: Step::Choose,
            cloud_voice: None,
        }
    }

    pub fn visible(&self, injected: bool) -> bool {
        self.active && !self.dismissed && !injected
    }

    pub(super) fn choose_engine(&mut self, draft: &mut Settings, local: bool) {
        self.step = Step::Configure;
        // Discard or a tray voice change may have replaced the local draft.
        let local_override = draft.local_stt.mode == LocalMode::Primary
            && draft.voice.default == VoiceName::Verbatim;
        if local {
            if !local_override {
                self.remember_cloud_voice(draft.voice.default);
            }
            draft.local_stt.mode = LocalMode::Primary;
            draft.voice.default = VoiceName::Verbatim;
        } else {
            if let Some(voice) = self.cloud_voice.take().filter(|_| local_override) {
                draft.voice.default = voice;
            }
            draft.local_stt.mode = LocalMode::Off;
        }
    }

    pub(super) fn remember_cloud_voice(&mut self, voice: VoiceName) {
        self.cloud_voice = Some(voice);
    }
}

pub fn ready(local: bool, model_ready: bool, provider_passed: bool) -> bool {
    if local {
        model_ready
    } else {
        provider_passed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_dictation_or_dismissal_retires_first_run() {
        assert!(!GetStarted::new(false).visible(false));
        let mut setup = GetStarted::new(true);
        assert!(setup.visible(false));
        setup.step = Step::Try;
        assert!(
            setup.visible(false),
            "the last screen is not a successful dictation"
        );
        assert!(!setup.visible(true));
        setup.dismissed = true;
        assert!(!setup.visible(false));
    }

    #[test]
    fn readiness_follows_the_selected_engine() {
        assert!(!ready(true, false, true));
        assert!(ready(true, true, false));
        assert!(!ready(false, true, false));
        assert!(ready(false, false, true));
    }

    #[test]
    fn backtracking_from_local_restores_the_actual_cloud_voice() {
        for voice in [
            VoiceName::Clean,
            VoiceName::Professional,
            VoiceName::Verbatim,
        ] {
            let mut draft = Settings::default();
            draft.voice.default = voice;
            let mut setup = GetStarted::new(true);
            for _ in 0..2 {
                setup.choose_engine(&mut draft, true);
                assert_eq!(draft.local_stt.mode, LocalMode::Primary);
                assert_eq!(draft.voice.default, VoiceName::Verbatim);
                setup.step = Step::Choose;
            }
            setup.choose_engine(&mut draft, false);
            assert_eq!(draft.local_stt.mode, LocalMode::Off);
            assert_eq!(draft.voice.default, voice);
        }
    }

    #[test]
    fn returning_to_cloud_keeps_a_later_tray_edit() {
        for choose_local_again in [false, true] {
            let mut draft = Settings::default();
            let mut setup = GetStarted::new(true);
            setup.choose_engine(&mut draft, true);
            draft.voice.default = VoiceName::Grammar;
            if choose_local_again {
                setup.choose_engine(&mut draft, true);
            }
            setup.choose_engine(&mut draft, false);
            assert_eq!(draft.voice.default, VoiceName::Grammar);
        }
    }
}
