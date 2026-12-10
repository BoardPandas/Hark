//! Pure routing for the shared native keyboard hook (Windows, Linux, macOS).
//!
//! - Dictation keeps its full press/release edge stream, plus `Cancel` when a
//!   superset paste-last shortcut (such as `LCtrl+LWin+V` over `LCtrl+LWin`)
//!   engages mid-hold.
//! - The meeting chord emits a toggle once on its physical engage edge.
//! - The paste-last chord arms on engage and emits `PasteLast` once EVERY key
//!   of that chord has been released, so held modifiers (`LWin`, `LAlt`, ...)
//!   cannot bleed into Hark's synthesized `Ctrl+V`.

use crate::edges::swallowable_paste_trigger;
use crate::{ChordTracker, PttChord, PttEvent, PttKeyCode};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutEvent {
    Dictation(PttEvent),
    MeetingToggle,
    PasteLast,
}

pub(crate) struct ShortcutTracker {
    ptt: ChordTracker,
    meeting: Option<ChordTracker>,
    paste_last: Option<ChordTracker>,
    /// True from the moment `paste_last` engages until every key in
    /// `paste_last` has been released (at which point `PasteLast` fires).
    paste_pending: bool,
    /// True while a push-to-talk hold has been superseded by `paste_last`,
    /// suppressing the trailing `PttEvent::Up` (or same-edge `Down`).
    ptt_suppressed: bool,
}

impl ShortcutTracker {
    pub(crate) fn new(
        ptt: PttChord,
        swallow_locks: bool,
        meeting: Option<PttChord>,
        paste_last: Option<PttChord>,
    ) -> Self {
        let paste_tracker = paste_last.map(|chord| {
            let swallow = if cfg!(windows) {
                swallowable_paste_trigger(&chord)
            } else {
                None
            };
            ChordTracker::with_swallowed_index(chord, swallow)
        });
        Self {
            ptt: ChordTracker::with_lock_suppression(ptt, swallow_locks),
            meeting: meeting.map(ChordTracker::new),
            paste_last: paste_tracker,
            paste_pending: false,
            ptt_suppressed: false,
        }
    }

    pub(crate) fn on_event(
        &mut self,
        key: PttKeyCode,
        down: bool,
        injected: bool,
        mut physical: impl FnMut(PttKeyCode) -> bool,
        now: Instant,
    ) -> [Option<ShortcutEvent>; 3] {
        let ptt_was_engaged = self.ptt.is_engaged();
        let mut ptt_event = self
            .ptt
            .on_event_verified(key, down, injected, &mut physical, now);
        let meeting = self
            .meeting
            .as_mut()
            .and_then(|tracker| tracker.on_event_verified(key, down, injected, &mut physical, now));
        let paste_edge = self
            .paste_last
            .as_mut()
            .and_then(|tracker| tracker.on_event_verified(key, down, injected, physical, now));

        let mut paste_fire = None;
        if let Some(paste) = &self.paste_last {
            if paste_edge == Some(PttEvent::Down) {
                self.paste_pending = true;
                if ptt_event == Some(PttEvent::Down) {
                    // Both chords completed on the same key-down (e.g. V held
                    // first, then LCtrl, then LWin): suppress PTT completely.
                    ptt_event = None;
                    self.ptt_suppressed = true;
                } else if ptt_was_engaged && !self.ptt_suppressed {
                    // PTT was already recording when the extra key completed
                    // paste-last: cancel the in-progress recording silently.
                    ptt_event = Some(PttEvent::Cancel);
                    self.ptt_suppressed = true;
                }
            }
            if self.paste_pending && paste.none_down() {
                self.paste_pending = false;
                paste_fire = Some(ShortcutEvent::PasteLast);
            }
        }

        // Drop trailing PTT release for a hold superseded by paste-last, and
        // clear suppression once PTT has disengaged so the next hold works.
        if self.ptt_suppressed {
            match ptt_event {
                Some(PttEvent::Up | PttEvent::UpMissed) => {
                    ptt_event = None;
                    self.ptt_suppressed = false;
                }
                Some(PttEvent::Down) => {
                    ptt_event = None;
                }
                _ if !self.ptt.is_engaged() => {
                    self.ptt_suppressed = false;
                }
                _ => {}
            }
        }

        [
            ptt_event.map(ShortcutEvent::Dictation),
            (meeting == Some(PttEvent::Down)).then_some(ShortcutEvent::MeetingToggle),
            paste_fire,
        ]
    }

    /// Replay a kernel edge before the remaining buffered transitions. A
    /// member's next release proves it is held now; its next press proves it
    /// is up now. Only members without a queued transition use the live poll,
    /// preserving stale-member rejection without applying future releases to
    /// an earlier shortcut. Linux drops auto-repeat before this boundary.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn on_buffered_event(
        &mut self,
        key: PttKeyCode,
        down: bool,
        remaining: &[(PttKeyCode, bool)],
        mut physical: impl FnMut(PttKeyCode) -> bool,
        now: Instant,
    ) -> [Option<ShortcutEvent>; 3] {
        self.on_event(
            key,
            down,
            false,
            |member| {
                remaining
                    .iter()
                    .find(|(next, _)| *next == member)
                    .map_or_else(|| physical(member), |(_, next_down)| !*next_down)
            },
            now,
        )
    }

    /// Heal releases for every tracker, but only an unsuppressed dictation
    /// hold emits an outgoing release event. Never manufacture a meeting
    /// toggle or a paste-last action from a watchdog poll.
    pub(crate) fn resync(
        &mut self,
        mut physical: impl FnMut(PttKeyCode) -> bool,
        now: Instant,
    ) -> Option<ShortcutEvent> {
        let mut ptt = self.ptt.resync_released(&mut physical, now);
        if self.ptt_suppressed && (ptt.is_some() || !self.ptt.is_engaged()) {
            ptt = None;
            self.ptt_suppressed = false;
        }
        if let Some(meeting) = &mut self.meeting {
            meeting.resync_released(&mut physical, now);
        }
        if let Some(paste) = &mut self.paste_last {
            if (self.paste_pending || paste.is_engaged())
                && paste.resync_held_members(physical, now)
            {
                self.paste_pending = false;
            }
        }
        ptt.map(ShortcutEvent::Dictation)
    }

    /// Drop any held keys when a tap is disabled or capture mode starts
    /// (macOS): emits `Dictation(Up)` for an unsuppressed dictation hold,
    /// without firing `MeetingToggle` or `PasteLast`.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn release_all(&mut self, now: Instant) -> Option<ShortcutEvent> {
        self.paste_pending = false;
        let mut ptt_out = None;
        for key in crate::ALL_KEYS {
            let [ptt, _, _] = self.on_event(key, false, false, |_| false, now);
            if ptt.is_some() {
                ptt_out = ptt;
            }
        }
        self.ptt_suppressed = false;
        self.paste_pending = false;
        ptt_out
    }

    pub(crate) fn engaged(&self) -> bool {
        self.ptt.is_engaged()
            || self.meeting.as_ref().is_some_and(ChordTracker::is_engaged)
            || self.paste_pending
            || self
                .paste_last
                .as_ref()
                .is_some_and(ChordTracker::is_engaged)
    }

    // Windows-only: the Linux hook cannot swallow a key without grabbing the
    // whole device, so it never asks.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn swallow(&self, key: PttKeyCode, down: bool, injected: bool) -> bool {
        self.ptt.swallow(key, down, injected)
            || self
                .paste_last
                .as_ref()
                .is_some_and(|p| p.swallow(key, down, injected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PttKeyCode as K;

    fn tracker() -> ShortcutTracker {
        ShortcutTracker::new(
            PttChord::parse("LCtrl+F12").unwrap(),
            true,
            Some(PttChord::parse("LCtrl+F11").unwrap()),
            None,
        )
    }

    fn tracker_with_paste(ptt: &str, paste: &str) -> ShortcutTracker {
        ShortcutTracker::new(
            PttChord::parse(ptt).unwrap(),
            true,
            Some(PttChord::parse("LCtrl+F11").unwrap()),
            Some(PttChord::parse(paste).unwrap()),
        )
    }

    fn press(t: &mut ShortcutTracker, key: PttKeyCode, down: bool) -> Vec<ShortcutEvent> {
        t.on_event(key, down, false, |_| true, Instant::now())
            .into_iter()
            .flatten()
            .collect()
    }

    fn buffered(
        t: &mut ShortcutTracker,
        edges: &[(PttKeyCode, bool)],
        physically_held: bool,
    ) -> Vec<ShortcutEvent> {
        let now = Instant::now();
        edges
            .iter()
            .enumerate()
            .flat_map(|(index, &(key, down))| {
                t.on_buffered_event(key, down, &edges[index + 1..], |_| physically_held, now)
                    .into_iter()
                    .flatten()
            })
            .collect()
    }

    #[test]
    fn buffered_complete_dictation_survives_final_released_key_state() {
        let mut t = tracker();
        let edges = [
            (K::LCtrl, true),
            (K::F12, true),
            (K::LCtrl, false),
            (K::F12, false),
        ];
        assert_eq!(
            buffered(&mut t, &edges, false),
            [
                ShortcutEvent::Dictation(PttEvent::Down),
                ShortcutEvent::Dictation(PttEvent::Up),
            ]
        );
        assert!(!t.engaged());
    }

    #[test]
    fn buffered_meeting_toggle_fires_once_with_interleaved_dictation() {
        let mut t = tracker();
        let edges = [
            (K::LCtrl, true),
            (K::F12, true),
            (K::F11, true),
            (K::F11, true),
            (K::F12, false),
            (K::F11, false),
            (K::LCtrl, false),
        ];
        assert_eq!(
            buffered(&mut t, &edges, false),
            [
                ShortcutEvent::Dictation(PttEvent::Down),
                ShortcutEvent::MeetingToggle,
                ShortcutEvent::Dictation(PttEvent::Up),
            ]
        );
        assert!(!t.engaged());
    }

    #[test]
    fn buffered_release_preserves_a_modifier_pressed_in_an_earlier_batch() {
        let mut t = tracker();
        press(&mut t, K::LCtrl, true);
        let edges = [(K::F11, true), (K::LCtrl, false), (K::F11, false)];
        assert_eq!(
            buffered(&mut t, &edges, false),
            [ShortcutEvent::MeetingToggle]
        );
        assert!(!t.engaged());
    }

    #[test]
    fn buffered_events_reject_a_stale_modifier_without_a_queued_transition() {
        let mut t = tracker();
        press(&mut t, K::LCtrl, true);
        // A missed release, e.g. after device removal, is still checked when
        // a subsequent batch tries to complete the shortcut with a bare F11.
        assert!(buffered(&mut t, &[(K::F11, true), (K::F11, false)], false).is_empty());
        assert!(!t.engaged());
    }

    #[test]
    fn buffered_later_press_cannot_retroactively_complete_an_earlier_chord() {
        let mut t = tracker();
        press(&mut t, K::LCtrl, true);
        // Ctrl's old release was missed. Its next press proves it was not
        // held during the preceding F11 tap, even if the final poll says down.
        let edges = [(K::F11, true), (K::F11, false), (K::LCtrl, true)];
        assert!(buffered(&mut t, &edges, true).is_empty());
        assert!(!t.engaged());
    }

    #[test]
    fn buffered_holds_still_heal_missed_releases_without_a_meeting_toggle() {
        let mut t = tracker();
        let edges = [(K::LCtrl, true), (K::F12, true), (K::F11, true)];
        assert_eq!(
            buffered(&mut t, &edges, true),
            [
                ShortcutEvent::Dictation(PttEvent::Down),
                ShortcutEvent::MeetingToggle
            ]
        );
        assert_eq!(
            t.resync(|_| false, Instant::now()),
            Some(ShortcutEvent::Dictation(PttEvent::UpMissed))
        );
        assert!(!t.engaged());
        assert_eq!(t.resync(|_| false, Instant::now()), None);
    }

    #[test]
    fn conflicts_are_order_independent_and_include_subsets() {
        let ptt = PttChord::parse("LCtrl+LWin").unwrap();
        for other in ["lwin+lctrl", "LCtrl+LWin+M", "LCtrl", "LCtrl+LWin+LCtrl"] {
            let other = PttChord::parse(other).unwrap();
            assert!(ptt.conflicts_with(&other));
            assert!(other.conflicts_with(&ptt));
        }
        assert!(!ptt.conflicts_with(&PttChord::parse("LCtrl+F11").unwrap()));
    }

    #[test]
    fn meeting_engage_toggles_once_and_never_emits_dictation_edges() {
        let mut t = tracker();
        assert!(press(&mut t, K::LCtrl, true).is_empty());
        assert_eq!(press(&mut t, K::F11, true), [ShortcutEvent::MeetingToggle]);
        assert!(press(&mut t, K::F11, true).is_empty());
        assert!(press(&mut t, K::F11, false).is_empty());
        assert_eq!(press(&mut t, K::F11, true), [ShortcutEvent::MeetingToggle]);
    }

    #[test]
    fn watchdog_stays_armed_until_both_chords_release() {
        let mut t = tracker();
        press(&mut t, K::LCtrl, true);
        assert_eq!(
            press(&mut t, K::F12, true),
            [ShortcutEvent::Dictation(PttEvent::Down)]
        );
        assert_eq!(press(&mut t, K::F11, true), [ShortcutEvent::MeetingToggle]);
        assert_eq!(
            press(&mut t, K::F12, false),
            [ShortcutEvent::Dictation(PttEvent::Up)]
        );
        assert!(t.engaged());
        press(&mut t, K::F11, false);
        assert!(!t.engaged());
    }

    #[test]
    fn missed_meeting_release_heals_without_toggling_and_next_press_works() {
        let mut t = tracker();
        press(&mut t, K::LCtrl, true);
        press(&mut t, K::F11, true);
        // Confirm the held keys once, then the next poll sees their release.
        assert_eq!(t.resync(|_| true, Instant::now()), None);
        assert_eq!(t.resync(|_| false, Instant::now()), None);
        assert!(!t.engaged());
        press(&mut t, K::LCtrl, true);
        assert_eq!(press(&mut t, K::F11, true), [ShortcutEvent::MeetingToggle]);
    }

    #[test]
    fn injected_keys_and_stale_other_members_cannot_toggle() {
        let mut t = tracker();
        for key in [K::LCtrl, K::F11] {
            assert_eq!(
                t.on_event(key, true, true, |_| true, Instant::now()),
                [None, None, None]
            );
        }
        press(&mut t, K::LCtrl, true);
        // After held-evidence expires, a missed modifier release cannot turn
        // the meeting shortcut into a bare F11 key.
        let later = Instant::now() + crate::edges::HELD_EVIDENCE * 2;
        assert_eq!(
            t.on_event(K::F11, true, false, |_| false, later),
            [None, None, None]
        );
        assert!(!t.engaged());
    }

    #[test]
    fn ptt_plus_v_cancels_recording_and_fires_paste_last_only_after_full_release() {
        let mut t = tracker_with_paste("LCtrl+LWin", "LCtrl+LWin+V");
        assert!(press(&mut t, K::LCtrl, true).is_empty());
        assert_eq!(
            press(&mut t, K::LWin, true),
            [ShortcutEvent::Dictation(PttEvent::Down)]
        );
        // Pressing V cancels the in-progress PTT hold without firing PasteLast
        // while LCtrl and LWin are still physically down.
        assert_eq!(
            press(&mut t, K::V, true),
            [ShortcutEvent::Dictation(PttEvent::Cancel)]
        );
        if cfg!(windows) {
            assert!(t.swallow(K::V, true, false));
            assert!(!t.swallow(K::V, false, false));
        }
        // Releasing V first must neither fire PasteLast nor emit PTT Up/Down.
        assert!(press(&mut t, K::V, false).is_empty());
        assert!(t.engaged(), "watchdog stays armed until all keys release");
        // Releasing LWin drops the suppressed PTT Up; LCtrl is still held.
        assert!(press(&mut t, K::LWin, false).is_empty());
        assert!(t.engaged());
        // Final release fires PasteLast cleanly with no modifiers held.
        assert_eq!(press(&mut t, K::LCtrl, false), [ShortcutEvent::PasteLast]);
        assert!(!t.engaged());

        // Subsequent ordinary PTT hold still works immediately.
        assert!(press(&mut t, K::LCtrl, true).is_empty());
        assert_eq!(
            press(&mut t, K::LWin, true),
            [ShortcutEvent::Dictation(PttEvent::Down)]
        );
        assert_eq!(
            press(&mut t, K::LWin, false),
            [ShortcutEvent::Dictation(PttEvent::Up)]
        );
    }

    #[test]
    fn v_held_before_ptt_suppresses_dictation_down_entirely() {
        let mut t = tracker_with_paste("LCtrl+LWin", "LCtrl+LWin+V");
        assert!(press(&mut t, K::V, true).is_empty());
        assert!(!t.swallow(K::V, true, false));
        assert!(press(&mut t, K::LCtrl, true).is_empty());
        // LWin completes both chords on the same edge: PTT never even starts.
        assert!(press(&mut t, K::LWin, true).is_empty());
        assert!(press(&mut t, K::LCtrl, false).is_empty());
        assert!(press(&mut t, K::LWin, false).is_empty());
        assert_eq!(press(&mut t, K::V, false), [ShortcutEvent::PasteLast]);
        assert!(!t.engaged());
    }

    #[test]
    fn disjoint_paste_last_fires_on_final_release_without_touching_ptt() {
        let mut t = tracker_with_paste("LCtrl+LWin", "LAlt+V");
        assert!(press(&mut t, K::LAlt, true).is_empty());
        assert!(press(&mut t, K::V, true).is_empty());
        // LAlt+V has no non-menu masking key besides V, so never swallow V.
        assert!(!t.swallow(K::V, true, false));
        assert!(press(&mut t, K::V, false).is_empty());
        assert_eq!(press(&mut t, K::LAlt, false), [ShortcutEvent::PasteLast]);
        assert!(!t.engaged());
    }

    #[test]
    fn watchdog_heals_lost_paste_last_release_without_surprise_paste() {
        let mut t = tracker_with_paste("LCtrl+LWin", "LCtrl+LWin+V");
        press(&mut t, K::LCtrl, true);
        press(&mut t, K::LWin, true);
        assert_eq!(
            press(&mut t, K::V, true),
            [ShortcutEvent::Dictation(PttEvent::Cancel)]
        );
        press(&mut t, K::V, false);
        // Simulate missed LCtrl/LWin releases after held-evidence expires.
        let later = Instant::now() + crate::edges::HELD_EVIDENCE * 2;
        assert_eq!(t.resync(|_| false, later), None);
        assert!(!t.engaged());

        // Next dictation works cleanly.
        press(&mut t, K::LCtrl, true);
        assert_eq!(
            press(&mut t, K::LWin, true),
            [ShortcutEvent::Dictation(PttEvent::Down)]
        );
    }

    #[test]
    fn release_all_never_fires_paste_last_or_suppressed_ptt_up() {
        let mut t = tracker_with_paste("LCtrl+LWin", "LCtrl+LWin+V");
        press(&mut t, K::LCtrl, true);
        press(&mut t, K::LWin, true);
        assert_eq!(
            press(&mut t, K::V, true),
            [ShortcutEvent::Dictation(PttEvent::Cancel)]
        );
        assert_eq!(t.release_all(Instant::now()), None);
        assert!(!t.engaged());
    }
}
