//! Hands-free dictation: double-tap the push-to-talk shortcut to keep
//! recording with the keys up, tap it again to stop, Esc to discard.
//!
//! Sits between the hotkey listener and admission, turning raw edges into the
//! edges an ordinary hold would have made, so nothing after it knows the
//! difference. Recording starts on the first press, exactly as it does for a
//! hold: a tap's release is kept back for [`GAP`], and a second tap inside it
//! turns the same recording hands-free. Nothing is captured twice and nothing
//! said during the second tap is lost.
//!
//! Pure: callers supply the clock. Switched off, every edge passes untouched.

use hark_hotkey::PttEvent;
use std::time::{Duration, Instant};

/// A press shorter than this is a tap. Real words take longer, so an ordinary
/// dictation is never the one that waits out [`GAP`].
pub(crate) const TAP: Duration = Duration::from_millis(300);

/// How long after a tap the next press still makes it a double tap.
pub(crate) const GAP: Duration = Duration::from_millis(400);

/// Stop this far short of `max_hold_s`. The window keeps only the most recent
/// `max_hold_s` of a longer recording, and a live stream refuses to go past it,
/// so stopping late would cost the opening words.
const MARGIN: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    /// The chord is down. `second`: it followed a tap closely enough that
    /// letting go quickly completes the double tap.
    Held {
        since: Instant,
        second: bool,
    },
    /// A tap ended at `up_abs`. Its release is delivered at `until` unless
    /// another press comes first.
    Tapped {
        until: Instant,
        up_abs: u64,
    },
    /// Recording with the keys up.
    Latched,
    /// The chord is down again; letting go ends the recording.
    Stopping,
}

/// What the caller should do with the event it just handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Nothing,
    /// Admit this edge, observed at this sample index.
    Edge(PttEvent, u64),
    /// The recording in progress is hands-free from here on.
    Latched,
    /// Throw the recording away.
    Discard,
}

pub(crate) struct HandsFree {
    enabled: bool,
    limit: Duration,
    phase: Phase,
    /// When the recording in progress began, for `limit`.
    began: Option<Instant>,
}

impl HandsFree {
    pub(crate) fn new(enabled: bool, max_hold_s: u32) -> Self {
        Self {
            enabled,
            limit: Duration::from_secs(u64::from(max_hold_s)).saturating_sub(MARGIN),
            phase: Phase::Idle,
            began: None,
        }
    }

    /// When [`Self::expire`] next has something to do.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Tapped { until, .. } => Some(until),
            Phase::Latched | Phase::Stopping => self.began.map(|began| began + self.limit),
            Phase::Idle | Phase::Held { .. } => None,
        }
    }

    /// Deliver a release that is due: a lone tap's, or the one that ends a
    /// hands-free recording at the longest Hark will keep.
    pub(crate) fn expire(&mut self, at_abs: u64, now: Instant) -> Step {
        if self.deadline().is_none_or(|due| now < due) {
            return Step::Nothing;
        }
        let up_abs = match self.phase {
            Phase::Tapped { up_abs, .. } => up_abs,
            _ => at_abs,
        };
        self.finish(Step::Edge(PttEvent::Up, up_abs))
    }

    pub(crate) fn on_event(&mut self, event: PttEvent, at_abs: u64, now: Instant) -> Step {
        let pass = Step::Edge(event, at_abs);
        if !self.enabled || matches!(event, PttEvent::Intercepted(_)) {
            return pass;
        }
        match (self.phase, event) {
            (Phase::Idle, PttEvent::Down) => {
                self.began = Some(now);
                self.phase = Phase::Held {
                    since: now,
                    second: false,
                };
                pass
            }
            (Phase::Held { since, second }, PttEvent::Up)
                if now.saturating_duration_since(since) < TAP =>
            {
                if second {
                    self.phase = Phase::Latched;
                    Step::Latched
                } else {
                    self.phase = Phase::Tapped {
                        until: now + GAP,
                        up_abs: at_abs,
                    };
                    Step::Nothing
                }
            }
            (Phase::Tapped { .. }, PttEvent::Down) => {
                self.phase = Phase::Held {
                    since: now,
                    second: true,
                };
                Step::Nothing
            }
            (Phase::Latched, PttEvent::Down) => {
                self.phase = Phase::Stopping;
                Step::Nothing
            }
            // Stop on the release, as a hold does, so the chord's modifiers
            // are on their way up before anything is pasted. A release the
            // hook missed is still a deliberate stop, however long the
            // recording: `UpMissed` would have the worker refuse a long one.
            (Phase::Stopping, PttEvent::Up | PttEvent::UpMissed) => {
                self.finish(Step::Edge(PttEvent::Up, at_abs))
            }
            // Paste-last grew out of this press. Minutes of speech are worth
            // more than a shortcut that cannot run while recording anyway.
            (Phase::Stopping, PttEvent::Cancel) => {
                self.phase = Phase::Latched;
                Step::Nothing
            }
            // Strays with the keys already up.
            (Phase::Tapped { .. } | Phase::Latched, _) => Step::Nothing,
            (Phase::Held { .. } | Phase::Stopping, PttEvent::Down) => Step::Nothing,
            _ => self.finish(pass),
        }
    }

    /// Esc means something only while recording hands-free. During a hold,
    /// letting go already ends it.
    pub(crate) fn on_escape(&mut self) -> Step {
        match self.phase {
            Phase::Latched | Phase::Stopping => self.finish(Step::Discard),
            _ => Step::Nothing,
        }
    }

    /// Admission turned the press away because Hark is busy, so there is no
    /// recording for a second tap to latch.
    pub(crate) fn refused(&mut self) {
        self.finish(Step::Nothing);
    }

    fn finish(&mut self, step: Step) -> Step {
        self.phase = Phase::Idle;
        self.began = None;
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PttEvent::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Feeds events at millisecond offsets; the sample index is the offset.
    struct Script {
        mode: HandsFree,
        zero: Instant,
    }

    impl Script {
        fn new(max_hold_s: u32) -> Self {
            Self {
                mode: HandsFree::new(true, max_hold_s),
                zero: Instant::now(),
            }
        }

        fn at(&mut self, t: u64, event: PttEvent) -> Step {
            self.mode.on_event(event, t, self.zero + ms(t))
        }

        fn due(&self) -> Option<u64> {
            self.mode
                .deadline()
                .map(|at| at.duration_since(self.zero).as_millis() as u64)
        }

        fn expire(&mut self, t: u64) -> Step {
            self.mode.expire(t, self.zero + ms(t))
        }

        fn latch(&mut self) {
            assert_eq!(self.at(0, Down), Step::Edge(Down, 0));
            assert_eq!(self.at(100, Up), Step::Nothing);
            assert_eq!(self.at(250, Down), Step::Nothing);
            assert_eq!(self.at(350, Up), Step::Latched);
        }
    }

    #[test]
    fn switched_off_every_edge_passes_and_nothing_is_ever_due() {
        let mut mode = HandsFree::new(false, 120);
        let now = Instant::now();
        for event in [Down, Up, Down, Up, UpMissed, Cancel] {
            assert_eq!(mode.on_event(event, 7, now), Step::Edge(event, 7));
            assert_eq!(mode.deadline(), None);
        }
        assert_eq!(mode.on_escape(), Step::Nothing);
    }

    #[test]
    fn an_ordinary_hold_is_untouched() {
        let mut s = Script::new(120);
        assert_eq!(s.at(0, Down), Step::Edge(Down, 0));
        assert_eq!(s.due(), None);
        assert_eq!(s.at(300, Up), Step::Edge(Up, 300));
        assert_eq!(s.due(), None);
    }

    #[test]
    fn a_double_tap_records_until_the_next_tap_is_let_go() {
        let mut s = Script::new(120);
        s.latch();
        assert_eq!(s.at(60_000, Down), Step::Nothing);
        assert_eq!(s.at(60_090, Up), Step::Edge(Up, 60_090));
        // Ready for the next dictation, held or hands-free.
        assert_eq!(s.at(61_000, Down), Step::Edge(Down, 61_000));
        assert_eq!(s.at(62_000, Up), Step::Edge(Up, 62_000));
    }

    #[test]
    fn a_lone_tap_ends_where_it_was_let_go_after_the_wait() {
        let mut s = Script::new(120);
        s.at(0, Down);
        assert_eq!(s.at(100, Up), Step::Nothing);
        assert_eq!(s.due(), Some(500));
        assert_eq!(s.expire(499), Step::Nothing);
        assert_eq!(s.expire(503), Step::Edge(Up, 100));
        assert_eq!(s.due(), None);
        assert_eq!(s.expire(600), Step::Nothing);
    }

    #[test]
    fn a_tap_followed_by_a_hold_is_push_to_talk() {
        let mut s = Script::new(120);
        s.at(0, Down);
        s.at(100, Up);
        assert_eq!(s.at(300, Down), Step::Nothing);
        assert_eq!(s.due(), None);
        assert_eq!(s.at(4_000, Up), Step::Edge(Up, 4_000));
    }

    #[test]
    fn escape_discards_only_a_hands_free_recording() {
        let mut s = Script::new(120);
        assert_eq!(s.mode.on_escape(), Step::Nothing);
        s.at(0, Down);
        assert_eq!(s.mode.on_escape(), Step::Nothing, "a hold is unaffected");
        assert_eq!(s.at(1_000, Up), Step::Edge(Up, 1_000));

        let mut s = Script::new(120);
        s.latch();
        assert_eq!(s.mode.on_escape(), Step::Discard);
        assert_eq!(s.mode.on_escape(), Step::Nothing, "auto-repeat");
        assert_eq!(s.due(), None);

        // Mid-tap too, and the release that follows is a stray to admission.
        let mut s = Script::new(120);
        s.latch();
        s.at(5_000, Down);
        assert_eq!(s.mode.on_escape(), Step::Discard);
        assert_eq!(s.at(5_100, Up), Step::Edge(Up, 5_100));
    }

    #[test]
    fn it_stops_by_itself_before_the_opening_words_would_be_lost() {
        let mut s = Script::new(2);
        s.latch();
        assert_eq!(s.due(), Some(1_750));
        assert_eq!(s.expire(1_749), Step::Nothing);
        assert_eq!(s.expire(1_752), Step::Edge(Up, 1_752));

        // Also with the stopping tap in progress.
        let mut s = Script::new(2);
        s.latch();
        s.at(1_700, Down);
        assert_eq!(s.expire(1_750), Step::Edge(Up, 1_750));
    }

    #[test]
    fn a_missed_release_of_the_stopping_tap_still_stops() {
        let mut s = Script::new(120);
        s.latch();
        s.at(9_000, Down);
        assert_eq!(s.at(9_500, UpMissed), Step::Edge(Up, 9_500));
    }

    #[test]
    fn a_missed_release_during_a_hold_keeps_its_meaning_and_is_never_a_tap() {
        let mut s = Script::new(120);
        s.at(0, Down);
        assert_eq!(s.at(250, UpMissed), Step::Edge(UpMissed, 250));
        assert_eq!(s.due(), None);
    }

    #[test]
    fn paste_last_cancels_a_hold_but_never_a_hands_free_recording() {
        let mut s = Script::new(120);
        s.at(0, Down);
        assert_eq!(s.at(90, Cancel), Step::Edge(Cancel, 90));

        let mut s = Script::new(120);
        s.latch();
        s.at(5_000, Down);
        assert_eq!(s.at(5_050, Cancel), Step::Nothing);
        s.at(8_000, Down);
        assert_eq!(s.at(8_080, Up), Step::Edge(Up, 8_080));
    }

    #[test]
    fn a_refused_press_cannot_become_a_double_tap() {
        let mut s = Script::new(120);
        s.at(0, Down);
        s.mode.refused();
        assert_eq!(s.at(100, Up), Step::Edge(Up, 100));
        assert_eq!(s.due(), None);
    }

    #[test]
    fn interception_reports_pass_in_every_phase() {
        let report = Intercepted(hark_hotkey::PttKeyCode::F12);
        let mut s = Script::new(120);
        assert_eq!(s.at(0, report), Step::Edge(report, 0));
        s.latch();
        assert_eq!(s.at(400, report), Step::Edge(report, 400));
        assert_eq!(s.at(900, Down), Step::Nothing);
        assert_eq!(s.at(950, Up), Step::Edge(Up, 950));
    }
}
