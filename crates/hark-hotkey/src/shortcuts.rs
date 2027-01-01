//! Pure routing for the shared native keyboard hook (Windows, Linux, macOS).
//!
//! - Dictation keeps its full press/release edge stream, plus `Cancel` when a
//!   superset paste-last shortcut (such as `LCtrl+LWin+V` over `LCtrl+LWin`)
//!   engages mid-hold.
//! - The meeting chord emits a toggle once on its physical engage edge.
//! - The paste-last chord arms on engage and emits `PasteLast` once EVERY key
//!   of that chord has been released, so held modifiers (`LWin`, `LAlt`, ...)
//!   cannot bleed into Hark's synthesized `Ctrl+V`.
//! - The edit chord reports its own hold. Its release is sent once EVERY key is
//!   up, for the same reason: Hark copies the selection right after it.
//! - Esc on its own is reported when asked for, so it can discard a hands-free
//!   recording. It is never part of a chord and never swallowed.

use crate::edges::{swallowable_paste_trigger, HELD_EVIDENCE};
use crate::{ChordTracker, PttChord, PttEvent, PttKeyCode};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutEvent {
    Dictation(PttEvent),
    MeetingToggle,
    PasteLast,
    /// A hold of the edit chord: `Down`, then `Up` or `UpMissed` once no key
    /// of it is held any more. Never overlaps a [`Self::Dictation`] hold.
    Edit(PttEvent),
    /// Esc went down with no modifier held. Sent only when
    /// [`Shortcuts::escape`] asks for it.
    Escape,
}

/// What one native listener watches for.
#[derive(Debug, Clone)]
pub struct Shortcuts {
    pub dictation: PttChord,
    /// Suppress the Caps/Scroll Lock toggle when the lock key is part of the
    /// dictation chord. Windows only; see [`crate::spawn_listener`].
    pub swallow_locks: bool,
    pub meeting: Option<PttChord>,
    pub paste_last: Option<PttChord>,
    /// Held to say what to do with the selected text.
    pub edit: Option<PttChord>,
    /// Report Esc as [`ShortcutEvent::Escape`]. Off unless hands-free
    /// dictation is on: nothing else has a use for the key.
    pub escape: bool,
}

impl Shortcuts {
    pub fn dictation(chord: PttChord, swallow_locks: bool) -> Self {
        Self {
            dictation: chord,
            swallow_locks,
            meeting: None,
            paste_last: None,
            edit: None,
            escape: false,
        }
    }

    /// Two chords that overlap cannot both be told apart. Paste-last may
    /// extend the dictation chord, and then takes over from it.
    pub(crate) fn conflict(&self) -> bool {
        let meeting = self.meeting.as_ref();
        let paste = self.paste_last.as_ref();
        let edit = self.edit.as_ref();
        meeting.is_some_and(|m| self.dictation.conflicts_with(m))
            || paste.is_some_and(|p| p.conflicts_as_paste_last(&self.dictation))
            || meeting.zip(paste).is_some_and(|(m, p)| m.conflicts_with(p))
            || [Some(&self.dictation), meeting, paste]
                .into_iter()
                .flatten()
                .any(|other| edit.is_some_and(|e| e.conflicts_with(other)))
    }
}

pub(crate) struct ShortcutTracker {
    ptt: ChordTracker,
    meeting: Option<ChordTracker>,
    paste_last: Option<ChordTracker>,
    edit: Option<ChordTracker>,
    /// An edit's `Down` was sent and its release was not yet.
    edit_open: bool,
    /// Only a strict superset can take over an active dictation.
    paste_extends_ptt: bool,
    /// An accepted paste waits for all its members to release. Starting a
    /// new dictation invalidates it before the worker can see the new text.
    paste_pending: bool,
    /// Only a lock make suppressed on PTT engagement is invisible to the
    /// OS. A lock pressed first must still pass physical verification.
    swallowed_lock: Option<(PttKeyCode, Instant)>,
    /// Continue suppressing repeats of the same make after a modifier
    /// comes up. A real break or a gap beyond auto-repeat ends the hold.
    swallowed_trigger: Option<(PttKeyCode, Instant)>,
    /// Its `Down` was withheld or cancelled for another shortcut.
    /// Suppression implies push-to-talk is still engaged. Its first release
    /// clears suppression without sending a trailing `PttEvent::Up`.
    ptt_suppressed: bool,
    escape: bool,
}

impl ShortcutTracker {
    pub(crate) fn watching(shortcuts: Shortcuts) -> Self {
        let mut tracker = Self::new(
            shortcuts.dictation,
            shortcuts.swallow_locks,
            shortcuts.meeting,
            shortcuts.paste_last,
        );
        tracker.edit = shortcuts.edit.map(ChordTracker::new);
        tracker.escape = shortcuts.escape;
        tracker
    }

    pub(crate) fn new(
        ptt: PttChord,
        swallow_locks: bool,
        meeting: Option<PttChord>,
        paste_last: Option<PttChord>,
    ) -> Self {
        let paste_extends_ptt = paste_last.as_ref().is_some_and(|paste| {
            paste.keys().len() > ptt.keys().len()
                && ptt.keys().iter().all(|key| paste.keys().contains(key))
        });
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
            edit: None,
            edit_open: false,
            paste_extends_ptt,
            paste_pending: false,
            swallowed_lock: None,
            swallowed_trigger: None,
            ptt_suppressed: false,
            escape: false,
        }
    }

    /// A physical Esc press. With a modifier held it belongs to the system or
    /// the app (Ctrl+Shift+Esc is Task Manager) and says nothing to Hark. The
    /// key state is read only when somebody asked for Esc.
    pub(crate) fn on_escape(
        &self,
        mut physical: impl FnMut(PttKeyCode) -> bool,
    ) -> Option<ShortcutEvent> {
        (self.escape
            && !crate::ALL_KEYS
                .iter()
                .any(|key| key.is_modifier() && physical(*key)))
        .then_some(ShortcutEvent::Escape)
    }

    pub(crate) fn on_event(
        &mut self,
        key: PttKeyCode,
        down: bool,
        injected: bool,
        mut physical: impl FnMut(PttKeyCode) -> bool,
        now: Instant,
    ) -> [Option<ShortcutEvent>; 4] {
        let mut ptt_event = self
            .ptt
            .on_event_verified(key, down, injected, &mut physical, now);
        let meeting = self
            .meeting
            .as_mut()
            .and_then(|tracker| tracker.on_event_verified(key, down, injected, &mut physical, now));
        if ptt_event == Some(PttEvent::Down) {
            self.paste_pending = false;
            self.swallowed_lock = self.ptt.swallow(key, down, injected).then_some((key, now));
        } else if let Some((lock, last)) = &mut self.swallowed_lock {
            if !injected && !down && *lock == key {
                self.swallowed_lock = None;
            } else if ptt_event == Some(PttEvent::Up) {
                // Another member released first. Give the invisible lock
                // its normal release window before relying on a poll.
                *last = now;
            }
        }

        let mut paste_fire = None;
        if let Some(paste) = &mut self.paste_last {
            // A fresh member press after partial release starts a new
            // gesture. In particular, never follow an ordinary Ctrl+V
            // with an older pending PasteLast when Ctrl finally releases.
            if self.paste_pending && !injected && down && paste.released_member(key) {
                self.paste_pending = false;
            }
            let hidden = self.swallowed_lock.filter(|_| self.ptt.is_engaged());
            let paste_edge = paste.on_event_verified(
                key,
                down,
                injected,
                |member| hidden.is_some_and(|(k, _)| k == member) || physical(member),
                now,
            );
            if paste_edge == Some(PttEvent::Down)
                && !self.edit_open
                && (self.paste_extends_ptt || !self.ptt.is_engaged())
            {
                self.paste_pending = true;
                if ptt_event == Some(PttEvent::Down) {
                    // Both chords completed on the same key-down (e.g. V held
                    // first, then LCtrl, then LWin): suppress PTT completely.
                    ptt_event = None;
                    self.ptt_suppressed = true;
                } else if self.ptt.is_engaged() && !self.ptt_suppressed {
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
            if !self.paste_pending {
                self.swallowed_trigger = None;
            } else if !injected {
                if paste.swallow(key, down, false) {
                    self.swallowed_trigger = Some((key, now));
                } else if let Some((trigger, last)) = self.swallowed_trigger {
                    if key == trigger {
                        self.swallowed_trigger = (down
                            && now.saturating_duration_since(last) < HELD_EVIDENCE)
                            .then_some((key, now));
                    }
                }
            }
        }

        let mut edit_out = None;
        if let Some(edit) = &mut self.edit {
            let edge = edit.on_event_verified(key, down, injected, &mut physical, now);
            if edge == Some(PttEvent::Down)
                && !self.edit_open
                && !self.paste_pending
                && !self.ptt.is_engaged()
            {
                self.edit_open = true;
                edit_out = Some(ShortcutEvent::Edit(PttEvent::Down));
            } else if self.edit_open && edit.none_down() {
                self.edit_open = false;
                edit_out = Some(ShortcutEvent::Edit(PttEvent::Up));
            }
        }
        // One recording at a time: push-to-talk engaged during an edit waits
        // for its next hold.
        if self.edit_open && ptt_event == Some(PttEvent::Down) {
            ptt_event = None;
            self.ptt_suppressed = true;
        }

        // Drop trailing PTT release for a hold superseded by paste-last, and
        // clear suppression once PTT has disengaged so the next hold works.
        if self.ptt_suppressed && ptt_event == Some(PttEvent::Up) {
            ptt_event = None;
            self.ptt_suppressed = false;
        }

        [
            ptt_event.map(ShortcutEvent::Dictation),
            (meeting == Some(PttEvent::Down)).then_some(ShortcutEvent::MeetingToggle),
            paste_fire,
            edit_out,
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
    ) -> [Option<ShortcutEvent>; 4] {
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

    /// Heal releases for every tracker, but only an unsuppressed dictation or
    /// edit hold emits an outgoing release event; never both, since an open
    /// edit suppresses dictation. Never manufacture a meeting
    /// toggle or a paste-last action from a watchdog poll.
    pub(crate) fn resync(
        &mut self,
        mut physical: impl FnMut(PttKeyCode) -> bool,
        now: Instant,
    ) -> Option<ShortcutEvent> {
        let mut ptt = self.ptt.resync_released(&mut physical, now);
        if ptt.is_some()
            || (!self.ptt.is_engaged()
                && self
                    .swallowed_lock
                    .is_some_and(|(_, last)| now.saturating_duration_since(last) >= HELD_EVIDENCE))
        {
            self.swallowed_lock = None;
        }
        if self.ptt_suppressed && ptt.is_some() {
            ptt = None;
            self.ptt_suppressed = false;
        }
        if let Some(meeting) = &mut self.meeting {
            meeting.resync_released(&mut physical, now);
        }
        if let Some(paste) = &mut self.paste_last {
            if (self.paste_pending || paste.is_engaged())
                && paste.resync_held_members(
                    |member| {
                        self.swallowed_lock.is_some_and(|(k, _)| k == member) || physical(member)
                    },
                    now,
                )
            {
                self.paste_pending = false;
                self.swallowed_trigger = None;
            }
        }
        let mut edit_out = None;
        if let Some(edit) = &mut self.edit {
            if (self.edit_open || edit.is_engaged())
                && edit.resync_held_members(&mut physical, now)
                && self.edit_open
            {
                self.edit_open = false;
                edit_out = Some(ShortcutEvent::Edit(PttEvent::UpMissed));
            }
        }
        ptt.map(ShortcutEvent::Dictation).or(edit_out)
    }

    /// Drop any held keys when a tap is disabled or capture mode starts
    /// (macOS): emits the `Up` of an unsuppressed dictation or edit hold,
    /// without firing `MeetingToggle` or `PasteLast`.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn release_all(&mut self, now: Instant) -> Option<ShortcutEvent> {
        self.paste_pending = false;
        let mut released = None;
        for key in crate::ALL_KEYS {
            let [ptt, _, _, edit] = self.on_event(key, false, false, |_| false, now);
            released = ptt.or(edit).or(released);
        }
        released
    }

    pub(crate) fn engaged(&self) -> bool {
        self.ptt.is_engaged()
            || self.meeting.as_ref().is_some_and(ChordTracker::is_engaged)
            || self.paste_pending
            || self.edit_open
            || [&self.paste_last, &self.edit]
                .into_iter()
                .flatten()
                .any(ChordTracker::is_engaged)
    }

    // Windows-only: the Linux hook cannot swallow a key without grabbing the
    // whole device, so it never asks.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn swallow(&self, key: PttKeyCode, down: bool, injected: bool) -> bool {
        self.ptt.swallow(key, down, injected)
            || (down && !injected && self.swallowed_trigger.is_some_and(|(k, _)| k == key))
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
    fn escape_is_reported_alone_and_only_when_asked_for() {
        let mut shortcuts = Shortcuts::dictation(PttChord::parse("LCtrl+F12").unwrap(), true);
        let quiet = ShortcutTracker::watching(shortcuts.clone());
        assert_eq!(quiet.on_escape(|_| panic!("no key state needed")), None);

        shortcuts.escape = true;
        let watching = ShortcutTracker::watching(shortcuts);
        assert_eq!(watching.on_escape(|_| false), Some(ShortcutEvent::Escape));
        // A held letter is someone typing; a held modifier is another shortcut.
        assert_eq!(
            watching.on_escape(|key| key == K::A),
            Some(ShortcutEvent::Escape)
        );
        for modifier in [K::LCtrl, K::RShift, K::LAlt, K::RWin] {
            assert_eq!(watching.on_escape(|key| key == modifier), None);
        }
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
                [None; 4]
            );
        }
        press(&mut t, K::LCtrl, true);
        // After held-evidence expires, a missed modifier release cannot turn
        // the meeting shortcut into a bare F11 key.
        let later = Instant::now() + crate::edges::HELD_EVIDENCE * 2;
        assert_eq!(t.on_event(K::F11, true, false, |_| false, later), [None; 4]);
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
    fn unrelated_paste_cannot_interrupt_or_outlive_dictation() {
        for paste in ["LAlt+V", "LCtrl+F10"] {
            let mut t = tracker_with_paste("LCtrl+LWin", paste);
            let keys = PttChord::parse(paste).unwrap();
            press(&mut t, K::LCtrl, true);
            assert_eq!(
                press(&mut t, K::LWin, true),
                [ShortcutEvent::Dictation(PttEvent::Down)]
            );
            for &key in keys.keys() {
                assert!(press(&mut t, key, true).is_empty());
                assert!(!t.swallow(key, true, false));
            }
            for &key in keys.keys().iter().rev().filter(|&&k| k != K::LCtrl) {
                assert!(press(&mut t, key, false).is_empty());
            }
            assert_eq!(
                press(&mut t, K::LWin, false),
                [ShortcutEvent::Dictation(PttEvent::Up)]
            );
            assert!(press(&mut t, K::LCtrl, false).is_empty());
            assert!(!t.engaged());
        }
    }

    #[test]
    fn subsequent_dictation_invalidates_an_older_pending_paste() {
        let mut t = tracker_with_paste("LCtrl+LWin", "LCtrl+LWin+V");
        press(&mut t, K::LCtrl, true);
        press(&mut t, K::LWin, true);
        assert_eq!(
            press(&mut t, K::V, true),
            [ShortcutEvent::Dictation(PttEvent::Cancel)]
        );
        press(&mut t, K::V, false);
        press(&mut t, K::LWin, false);
        assert_eq!(
            press(&mut t, K::LWin, true),
            [ShortcutEvent::Dictation(PttEvent::Down)]
        );
        assert_eq!(
            press(&mut t, K::LWin, false),
            [ShortcutEvent::Dictation(PttEvent::Up)]
        );
        assert!(press(&mut t, K::LCtrl, false).is_empty());
        assert!(!t.engaged());
    }

    #[test]
    fn paste_verification_respects_a_lock_swallowed_by_push_to_talk() {
        for lock in [K::CapsLock, K::ScrollLock] {
            let mut t = tracker_with_paste(&format!("LCtrl+{lock}"), &format!("LCtrl+{lock}+V"));
            press(&mut t, K::LCtrl, true);
            press(&mut t, lock, true);
            assert!(t.swallow(lock, true, false));
            let now = Instant::now();
            let held = |k| k == K::LCtrl;
            assert_eq!(
                t.on_event(K::V, true, false, held, now),
                [
                    Some(ShortcutEvent::Dictation(PttEvent::Cancel)),
                    None,
                    None,
                    None
                ]
            );
            assert_eq!(t.resync(held, now), None);
            assert!(press(&mut t, K::V, false).is_empty());
            assert!(press(&mut t, lock, false).is_empty());
            assert_eq!(press(&mut t, K::LCtrl, false), [ShortcutEvent::PasteLast]);
        }
    }

    #[test]
    fn watchdog_waits_for_the_swallowed_lock_break_after_ctrl_releases() {
        for missed in [false, true] {
            let mut t = tracker_with_paste("LCtrl+CapsLock", "LCtrl+CapsLock+V");
            for key in [K::LCtrl, K::CapsLock, K::V] {
                press(&mut t, key, true);
            }
            press(&mut t, K::V, false);
            press(&mut t, K::LCtrl, false);
            let now = Instant::now();
            assert_eq!(t.resync(|_| false, now), None);
            assert!(t.engaged());
            if missed {
                assert_eq!(t.resync(|_| false, now + HELD_EVIDENCE), None);
            } else {
                assert_eq!(
                    press(&mut t, K::CapsLock, false),
                    [ShortcutEvent::PasteLast]
                );
            }
            assert!(!t.engaged());
        }
    }

    #[test]
    fn a_lock_pressed_first_remains_subject_to_stale_key_verification() {
        let mut t = tracker_with_paste("LCtrl+CapsLock", "LCtrl+CapsLock+V");
        press(&mut t, K::CapsLock, true);
        assert!(!t.swallow(K::CapsLock, true, false));
        press(&mut t, K::LCtrl, true);
        assert_eq!(
            t.on_event(K::V, true, false, |k| k == K::LCtrl, Instant::now()),
            [None; 4]
        );
        assert!(!t.swallow(K::V, true, false));
        assert_eq!(
            press(&mut t, K::LCtrl, false),
            [ShortcutEvent::Dictation(PttEvent::Up)]
        );
    }

    #[test]
    fn a_suppressed_paste_trigger_stays_suppressed_until_its_own_release() {
        let mut t = tracker_with_paste("LCtrl+LWin", "LCtrl+LWin+V");
        // Exercise Windows' suppression policy in the pure tracker on every host.
        let chord = PttChord::parse("LCtrl+LWin+V").unwrap();
        let index = swallowable_paste_trigger(&chord);
        t.paste_last = Some(ChordTracker::with_swallowed_index(chord, index));
        for key in [K::LCtrl, K::LWin, K::V] {
            press(&mut t, key, true);
        }
        assert!(t.swallow(K::V, true, false));
        assert!(press(&mut t, K::LWin, false).is_empty());
        assert!(press(&mut t, K::V, true).is_empty());
        assert!(t.swallow(K::V, true, false));
        assert!(!t.swallow(K::V, true, true));
        assert!(!t.swallow(K::V, false, false));
        assert!(press(&mut t, K::V, false).is_empty());
        assert!(press(&mut t, K::V, true).is_empty());
        assert!(
            !t.swallow(K::V, true, false),
            "a new Ctrl+V must pass through"
        );
        press(&mut t, K::V, false);
        assert!(
            press(&mut t, K::LCtrl, false).is_empty(),
            "do not paste a second payload"
        );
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

    fn tracker_with_edit(ptt: &str, edit: &str) -> ShortcutTracker {
        let mut shortcuts = Shortcuts::dictation(PttChord::parse(ptt).unwrap(), true);
        shortcuts.edit = Some(PttChord::parse(edit).unwrap());
        assert!(!shortcuts.conflict());
        ShortcutTracker::watching(shortcuts)
    }

    const EDIT_DOWN: ShortcutEvent = ShortcutEvent::Edit(PttEvent::Down);
    const EDIT_UP: ShortcutEvent = ShortcutEvent::Edit(PttEvent::Up);

    #[test]
    fn an_edit_ends_only_when_no_key_of_it_is_held() {
        let mut t = tracker_with_edit("LCtrl+LWin", "LCtrl+F9");
        assert!(press(&mut t, K::LCtrl, true).is_empty());
        assert_eq!(press(&mut t, K::F9, true), [EDIT_DOWN]);
        assert!(press(&mut t, K::F9, true).is_empty(), "auto-repeat");
        // Ctrl is still down: a copy chord sent now would carry it.
        assert!(press(&mut t, K::F9, false).is_empty());
        assert!(t.engaged(), "the watchdog has to see Ctrl come up");
        assert!(press(&mut t, K::F9, true).is_empty(), "still the same edit");
        assert!(press(&mut t, K::LCtrl, false).is_empty());
        assert_eq!(press(&mut t, K::F9, false), [EDIT_UP]);
        assert!(!t.engaged());
        // Keys that are not part of it neither start nor end one.
        for key in [K::F9, K::A] {
            assert!(press(&mut t, key, true).is_empty());
            assert!(press(&mut t, key, false).is_empty());
        }
    }

    #[test]
    fn dictation_and_edit_holds_never_overlap() {
        let mut t = tracker_with_edit("LCtrl+LWin", "LCtrl+F9");
        press(&mut t, K::LCtrl, true);
        assert_eq!(press(&mut t, K::F9, true), [EDIT_DOWN]);
        assert!(press(&mut t, K::LWin, true).is_empty());
        assert!(press(&mut t, K::LWin, false).is_empty());
        assert!(press(&mut t, K::F9, false).is_empty());
        assert_eq!(press(&mut t, K::LCtrl, false), [EDIT_UP]);

        press(&mut t, K::LCtrl, true);
        assert_eq!(
            press(&mut t, K::LWin, true),
            [ShortcutEvent::Dictation(PttEvent::Down)],
            "the withheld hold must not cost the next one"
        );
        assert!(press(&mut t, K::F9, true).is_empty());
        assert!(press(&mut t, K::F9, false).is_empty());
        assert_eq!(
            press(&mut t, K::LWin, false),
            [ShortcutEvent::Dictation(PttEvent::Up)]
        );
        assert!(press(&mut t, K::LCtrl, false).is_empty());
        assert!(!t.engaged());
    }

    #[test]
    fn a_lost_edit_release_is_healed_and_never_invents_a_press() {
        let mut t = tracker_with_edit("LCtrl+LWin", "LCtrl+F9");
        press(&mut t, K::LCtrl, true);
        assert_eq!(press(&mut t, K::F9, true), [EDIT_DOWN]);
        let now = Instant::now();
        assert_eq!(t.resync(|_| true, now), None);
        assert_eq!(t.resync(|key| key == K::LCtrl, now), None, "Ctrl is held");
        let missed = Some(ShortcutEvent::Edit(PttEvent::UpMissed));
        assert_eq!(t.resync(|_| false, now), missed);
        assert_eq!(t.resync(|_| true, now), None);
        assert!(!t.engaged());

        press(&mut t, K::LCtrl, true);
        press(&mut t, K::F9, true);
        assert_eq!(t.release_all(Instant::now()), Some(EDIT_UP));
        assert!(!t.engaged());
    }

    #[test]
    fn an_edit_chord_may_not_overlap_any_other() {
        let mut shortcuts = Shortcuts::dictation(PttChord::parse("LCtrl+LWin").unwrap(), true);
        shortcuts.meeting = PttChord::parse("LCtrl+F11").ok();
        shortcuts.paste_last = PttChord::parse("LCtrl+LWin+V").ok();
        for (edit, conflict) in [
            ("LCtrl+F9", false),
            ("LWin+LCtrl", true),
            ("LCtrl+LWin+F9", true),
            ("F11", true),
            ("LCtrl+LShift+F11", true),
        ] {
            shortcuts.edit = PttChord::parse(edit).ok();
            assert_eq!(shortcuts.conflict(), conflict, "{edit}");
        }
        shortcuts.paste_last = PttChord::parse("LAlt+F9").ok();
        shortcuts.edit = PttChord::parse("F9").ok();
        assert!(shortcuts.conflict());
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
        // A fresh hold must emit both edges after clearing the superseded one.
        press(&mut t, K::LCtrl, true);
        assert_eq!(
            press(&mut t, K::LWin, true),
            [ShortcutEvent::Dictation(PttEvent::Down)]
        );
        assert_eq!(
            press(&mut t, K::LCtrl, false),
            [ShortcutEvent::Dictation(PttEvent::Up)]
        );
    }
}
