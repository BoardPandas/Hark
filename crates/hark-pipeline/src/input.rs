//! Observe hotkey edges while transcription blocks on another worker.
//! Admission covers the entire hold and completion, including queued edges.
use crate::hands_free::{HandsFree, Step};
use crate::lifecycle::RunControl;
use hark_audio::ring::Consumer;
use hark_hotkey::PttEvent;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Instant;

/// Ordered inputs arriving from the hotkey listener for the dictation worker.
/// Keeping push-to-talk edges and `PasteLast` on one FIFO channel guarantees
/// a `PttEvent::Cancel` emitted on key-down is always processed before the
/// `PasteLast` emitted on key-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationInput {
    Ptt(PttEvent),
    PasteLast,
    /// A hold of the shortcut that edits the selected text.
    Edit(PttEvent),
    /// Esc, which discards a hands-free recording and is otherwise ignored.
    Escape,
}

/// What the words of a hold are for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// Text for the cursor.
    #[default]
    Dictate,
    /// What to do with the selected text.
    Edit,
}

pub(crate) struct Edge {
    pub event: PttEvent,
    pub at_abs: u64,
    pub purpose: Purpose,
}

/// Everything the worker thread blocks on: an admitted push-to-talk edge, a
/// paste-last trigger from the hotkey listener, or a request from the UI about
/// the held clip / last text. One merged channel, because std's `mpsc` has no
/// select and the worker must wake for either.
pub(crate) enum WorkerInput {
    Edge(Edge),
    /// The recording in progress no longer needs its keys held.
    HandsFree,
    /// Re-inject the last dictated transcript (honoured only while idle).
    PasteLast,
    /// Forget any cached last dictation text (e.g. after clearing History).
    ClearLastText,
    /// Transcribe the held clip again (honoured only while idle).
    RetryHeld,
    /// The user gave up on the held clip; drop it.
    DismissHeld,
}

#[derive(Default)]
struct Admission {
    /// Some(false) consumes the rest of a hold rejected while busy, even if
    /// transcription finishes before that hold's release.
    held: Option<bool>,
    /// The same for the edit shortcut. Its own slot, so that neither
    /// shortcut's release can end the other's recording.
    edit: Option<bool>,
    /// A superseding shortcut fires on the last key-up. Preserve the
    /// admission decision from its Cancel, even if the worker finishes first.
    takeover: Option<bool>,
}

impl Admission {
    fn observe(&mut self, event: PttEvent, at_abs: u64, run: &RunControl) -> Option<Edge> {
        let accepted = match event {
            PttEvent::Down => {
                if self.held.is_some() {
                    return None;
                }
                self.takeover = None;
                let accepted = run.start_cycle();
                self.held = Some(accepted);
                accepted
            }
            PttEvent::Up | PttEvent::UpMissed => self.held.take() == Some(true),
            PttEvent::Cancel => {
                self.takeover = self.held.take();
                self.takeover == Some(true)
            }
            PttEvent::Intercepted(_) => true,
        };
        accepted.then_some(Edge {
            event,
            at_abs,
            purpose: Purpose::Dictate,
        })
    }

    /// An edit is a plain hold: no hands-free, and nothing takes it over.
    fn observe_edit(
        &mut self,
        event: PttEvent,
        at_abs: u64,
        run: &RunControl,
    ) -> Option<WorkerInput> {
        let accepted = match event {
            PttEvent::Down if self.edit.is_none() => {
                let accepted = run.start_cycle();
                self.edit = Some(accepted);
                accepted
            }
            PttEvent::Up | PttEvent::UpMissed => self.edit.take() == Some(true),
            PttEvent::Down | PttEvent::Cancel | PttEvent::Intercepted(_) => false,
        };
        accepted.then_some(WorkerInput::Edge(Edge {
            event,
            at_abs,
            purpose: Purpose::Edit,
        }))
    }

    /// Esc, unlike a superseding shortcut, has no key-up of its own to fire on.
    fn discard(&mut self, at_abs: u64) -> Option<Edge> {
        (self.held.take() == Some(true)).then_some(Edge {
            event: PttEvent::Cancel,
            at_abs,
            purpose: Purpose::Dictate,
        })
    }

    fn apply(
        &mut self,
        step: Step,
        at_abs: u64,
        hands_free: &mut HandsFree,
        run: &RunControl,
    ) -> Option<WorkerInput> {
        match step {
            Step::Nothing => None,
            Step::Latched => Some(WorkerInput::HandsFree),
            Step::Discard => self.discard(at_abs).map(WorkerInput::Edge),
            Step::Edge(event, at_abs) => {
                let admitted = self.observe(event, at_abs, run);
                if admitted.is_none() {
                    hands_free.refused();
                }
                admitted.map(WorkerInput::Edge)
            }
        }
    }

    fn paste_last(&mut self, run: &RunControl) -> Option<WorkerInput> {
        // The worker is blocked during transcription. If we queue a busy
        // shortcut it will look idle on receipt and paste the result twice.
        // A queued Cancel is different: it will discard its hold first.
        self.takeover
            .take()
            .unwrap_or_else(|| !run.has_active_cycle())
            .then_some(WorkerInput::PasteLast)
    }
}

/// Start the observer. Returns the worker's receiver plus a sender onto the
/// same channel for recovery requests; whoever keeps that sender must drop it
/// before waiting for the worker, or the worker's `recv` never disconnects.
pub(crate) fn route(
    input: Receiver<DictationInput>,
    clock: Consumer,
    mut hands_free: HandsFree,
    run: Arc<RunControl>,
) -> std::io::Result<(Receiver<WorkerInput>, Sender<WorkerInput>)> {
    let (tx, rx) = mpsc::channel();
    let commands = tx.clone();
    std::thread::Builder::new()
        .name("hark-dictation-input".into())
        .spawn(move || {
            let mut admission = Admission::default();
            loop {
                let item = match hands_free.deadline() {
                    None => input.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    Some(due) => input.recv_timeout(due.saturating_duration_since(Instant::now())),
                };
                if run.is_cancelled() || item == Err(RecvTimeoutError::Disconnected) {
                    break;
                }
                let (at_abs, now) = (clock.total_written(), Instant::now());
                // A release that came due goes first: the press that follows
                // it belongs to the next dictation.
                let due = hands_free.expire(at_abs, now);
                let due = admission.apply(due, at_abs, &mut hands_free, &run);
                let out = match item {
                    Ok(DictationInput::Ptt(event)) => {
                        let step = hands_free.on_event(event, at_abs, now);
                        admission.apply(step, at_abs, &mut hands_free, &run)
                    }
                    Ok(DictationInput::Escape) => {
                        let step = hands_free.on_escape();
                        admission.apply(step, at_abs, &mut hands_free, &run)
                    }
                    Ok(DictationInput::PasteLast) => admission.paste_last(&run),
                    Ok(DictationInput::Edit(event)) => admission.observe_edit(event, at_abs, &run),
                    Err(_) => None,
                };
                if due
                    .into_iter()
                    .chain(out)
                    .any(|message| tx.send(message).is_err())
                {
                    break;
                }
            }
        })?;
    Ok((rx, commands))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_edges_keep_observed_positions_when_consumed_later() {
        let run = RunControl::default();
        let mut admission = Admission::default();
        let down = admission.observe(PttEvent::Down, 10, &run).unwrap();
        let up = admission.observe(PttEvent::Up, 90, &run).unwrap();
        assert_eq!((down.at_abs, up.at_abs), (10, 90));
        assert!(
            !run.start_cycle(),
            "queued work is already busy before the worker reads Up"
        );
    }

    #[test]
    fn cancel_closes_the_held_slot_so_paste_last_can_follow_in_order() {
        let run = RunControl::default();
        let mut admission = Admission::default();
        assert!(admission.observe(PttEvent::Down, 10, &run).is_some());
        let cancel = admission.observe(PttEvent::Cancel, 20, &run).unwrap();
        assert_eq!(cancel.event, PttEvent::Cancel);
        // A stray Cancel with no active hold is dropped.
        assert!(admission.observe(PttEvent::Cancel, 30, &run).is_none());
        // Once the worker finishes the cancelled cycle, the next Down admits.
        run.finish_cycle();
        assert!(admission.observe(PttEvent::Down, 40, &run).is_some());
    }

    #[test]
    fn a_takeover_of_a_rejected_hold_stays_rejected_through_the_last_key_release() {
        let run = RunControl::default();
        assert!(run.start_cycle());
        let mut admission = Admission::default();
        assert!(admission.observe(PttEvent::Down, 10, &run).is_none());
        assert!(admission.observe(PttEvent::Cancel, 20, &run).is_none());
        // The worker finishes after the user presses the additional key
        // but before the shortcut fires on the last key-up.
        run.finish_cycle();
        assert!(admission.paste_last(&run).is_none());
        assert!(admission.paste_last(&run).is_some());
    }

    #[test]
    fn a_busy_hold_stays_rejected_when_the_worker_finishes_before_release() {
        let run = RunControl::default();
        let mut admission = Admission::default();
        assert!(admission.observe(PttEvent::Down, 0, &run).is_some());
        assert!(admission.observe(PttEvent::Up, 10, &run).is_some());
        assert!(admission.observe(PttEvent::Down, 20, &run).is_none());
        run.finish_cycle();
        assert!(admission.observe(PttEvent::Down, 25, &run).is_none());
        assert!(admission.observe(PttEvent::UpMissed, 30, &run).is_none());
        assert!(admission.observe(PttEvent::Down, 40, &run).is_some());
        assert_eq!(
            admission.observe(PttEvent::Up, 50, &run).unwrap().at_abs,
            50
        );
    }

    #[test]
    fn an_edit_and_a_dictation_never_end_each_other() {
        let run = RunControl::default();
        let mut admission = Admission::default();
        let down = admission.observe_edit(PttEvent::Down, 10, &run);
        let Some(WorkerInput::Edge(down)) = down else {
            panic!("an idle pipeline admits an edit");
        };
        assert_eq!((down.at_abs, down.purpose), (10, Purpose::Edit));
        // Push-to-talk during the edit is refused through its own release.
        assert!(admission.observe(PttEvent::Down, 20, &run).is_none());
        assert!(admission.observe(PttEvent::Up, 30, &run).is_none());
        assert!(admission.paste_last(&run).is_none());
        let up = admission.observe_edit(PttEvent::UpMissed, 40, &run);
        assert!(matches!(up, Some(WorkerInput::Edge(edge)) if edge.at_abs == 40));

        // The edit is still being worked on, then a hands-free recording runs.
        assert!(admission.observe_edit(PttEvent::Down, 50, &run).is_none());
        run.finish_cycle();
        assert!(admission.observe_edit(PttEvent::Up, 60, &run).is_none());
        let dictation = admission.observe(PttEvent::Down, 70, &run).unwrap();
        assert_eq!(dictation.purpose, Purpose::Dictate);
        assert!(admission.observe_edit(PttEvent::Down, 80, &run).is_none());
        assert!(admission.observe_edit(PttEvent::Up, 90, &run).is_none());
        assert!(admission.observe(PttEvent::Up, 100, &run).is_some());
    }

    #[test]
    fn complete_busy_cycles_are_discarded_before_queueing() {
        let run = RunControl::default();
        assert!(run.start_cycle());
        let mut admission = Admission::default();
        for _ in 0..10 {
            assert!(admission.observe(PttEvent::Down, 10, &run).is_none());
            assert!(admission.observe(PttEvent::Up, 20, &run).is_none());
        }
        run.finish_cycle();
        assert!(admission.observe(PttEvent::Down, 30, &run).is_some());
    }

    #[test]
    fn paste_last_is_dropped_at_observation_during_completion_or_recovery() {
        let (_, consumer) = hark_audio::ring::ring(1_000);
        let run = Arc::new(RunControl::default());
        let (tx, input) = mpsc::channel();
        let (output, commands) =
            route(input, consumer, HandsFree::new(false, 120), run.clone()).unwrap();
        let barrier = DictationInput::Ptt(PttEvent::Intercepted(hark_hotkey::PttKeyCode::LCtrl));
        for event in [PttEvent::Down, PttEvent::Up] {
            tx.send(DictationInput::Ptt(event)).unwrap();
            assert!(matches!(output.recv(), Ok(WorkerInput::Edge(e)) if e.event == event));
        }
        // An independent paste chord and a chord that tried to take over
        // a busy (rejected) hold must both be gone before completion.
        tx.send(DictationInput::PasteLast).unwrap();
        tx.send(DictationInput::Ptt(PttEvent::Down)).unwrap();
        tx.send(DictationInput::Ptt(PttEvent::Cancel)).unwrap();
        tx.send(DictationInput::PasteLast).unwrap();
        tx.send(barrier).unwrap();
        assert!(matches!(output.recv(), Ok(WorkerInput::Edge(_))));
        run.finish_cycle();
        assert!(run.start_cycle()); // Held-clip recovery also occupies the worker.
        tx.send(DictationInput::PasteLast).unwrap();
        tx.send(barrier).unwrap();
        assert!(matches!(output.recv(), Ok(WorkerInput::Edge(_))));
        run.finish_cycle();
        tx.send(DictationInput::PasteLast).unwrap();
        drop(tx);
        drop(commands);
        assert!(matches!(output.recv(), Ok(WorkerInput::PasteLast)));
        assert!(output.recv().is_err());
    }

    #[test]
    fn threaded_observer_keeps_reading_while_completion_is_busy() {
        let (producer, consumer) = hark_audio::ring::ring(1_000);
        let run = Arc::new(RunControl::default());
        let (tx, input) = mpsc::channel();
        let (output, commands) =
            route(input, consumer, HandsFree::new(false, 120), run.clone()).unwrap();
        let edge = |input: WorkerInput| match input {
            WorkerInput::Edge(edge) => edge,
            _ => panic!("expected an edge"),
        };
        tx.send(DictationInput::Ptt(PttEvent::Down)).unwrap();
        assert_eq!(edge(output.recv().unwrap()).at_abs, 0);
        producer.push(&[0.2; 100]);
        tx.send(DictationInput::Ptt(PttEvent::Up)).unwrap();
        assert_eq!(edge(output.recv().unwrap()).at_abs, 100);

        tx.send(DictationInput::Ptt(PttEvent::Down)).unwrap();
        // Advisory events are an ordered barrier proving the busy Down
        // was consumed before completion, without timing assumptions.
        let warning = PttEvent::Intercepted(hark_hotkey::PttKeyCode::LCtrl);
        tx.send(DictationInput::Ptt(warning)).unwrap();
        assert!(matches!(
            edge(output.recv().unwrap()).event,
            PttEvent::Intercepted(_)
        ));
        run.finish_cycle();
        producer.push(&[0.2; 100]);
        tx.send(DictationInput::Ptt(PttEvent::Up)).unwrap();
        tx.send(DictationInput::Ptt(PttEvent::Down)).unwrap();
        let next = edge(output.recv().unwrap());
        assert!(matches!(next.event, PttEvent::Down));
        assert_eq!(next.at_abs, 200);
        // Cancel followed by PasteLast preserves strict FIFO order.
        tx.send(DictationInput::Ptt(PttEvent::Cancel)).unwrap();
        tx.send(DictationInput::PasteLast).unwrap();
        assert_eq!(edge(output.recv().unwrap()).event, PttEvent::Cancel);
        assert!(matches!(output.recv().unwrap(), WorkerInput::PasteLast));
        // Recovery requests share the worker's channel with the edges.
        commands.send(WorkerInput::RetryHeld).unwrap();
        assert!(matches!(output.recv().unwrap(), WorkerInput::RetryHeld));
        drop(tx);
        drop(commands);
        assert!(output.recv().is_err());
    }

    fn hands_free_route() -> (
        hark_audio::ring::Producer,
        Sender<DictationInput>,
        Receiver<WorkerInput>,
        Arc<RunControl>,
    ) {
        let (producer, consumer) = hark_audio::ring::ring(1_000);
        let run = Arc::new(RunControl::default());
        let (tx, input) = mpsc::channel();
        let (output, _) = route(input, consumer, HandsFree::new(true, 120), run.clone()).unwrap();
        (producer, tx, output, run)
    }

    fn tap(tx: &Sender<DictationInput>) {
        tx.send(DictationInput::Ptt(PttEvent::Down)).unwrap();
        tx.send(DictationInput::Ptt(PttEvent::Up)).unwrap();
    }

    #[test]
    fn a_double_tap_is_one_cycle_that_a_third_tap_ends() {
        let (producer, tx, output, run) = hands_free_route();
        tap(&tx);
        tap(&tx);
        assert!(matches!(output.recv(), Ok(WorkerInput::Edge(e)) if e.event == PttEvent::Down));
        assert!(matches!(output.recv(), Ok(WorkerInput::HandsFree)));
        assert!(run.has_active_cycle());
        // Paste-last has nothing to paste over a recording in progress.
        tx.send(DictationInput::PasteLast).unwrap();
        producer.push(&[0.2; 500]);
        tap(&tx);
        assert!(
            matches!(output.recv(), Ok(WorkerInput::Edge(e)) if e.event == PttEvent::Up && e.at_abs == 500)
        );
        drop(tx);
        assert!(output.recv().is_err(), "nothing else reached the worker");
    }

    #[test]
    fn escape_cancels_a_hands_free_recording_and_the_next_press_starts_afresh() {
        let (_producer, tx, output, run) = hands_free_route();
        tx.send(DictationInput::Escape).unwrap();
        tap(&tx);
        tap(&tx);
        tx.send(DictationInput::Escape).unwrap();
        tx.send(DictationInput::Escape).unwrap();
        assert!(matches!(output.recv(), Ok(WorkerInput::Edge(e)) if e.event == PttEvent::Down));
        assert!(matches!(output.recv(), Ok(WorkerInput::HandsFree)));
        assert!(matches!(output.recv(), Ok(WorkerInput::Edge(e)) if e.event == PttEvent::Cancel));
        run.finish_cycle();
        tx.send(DictationInput::Ptt(PttEvent::Down)).unwrap();
        assert!(matches!(output.recv(), Ok(WorkerInput::Edge(e)) if e.event == PttEvent::Down));
    }

    #[test]
    fn a_lone_tap_is_released_without_another_key_press() {
        let (_producer, tx, output, _run) = hands_free_route();
        tap(&tx);
        assert!(matches!(output.recv(), Ok(WorkerInput::Edge(e)) if e.event == PttEvent::Down));
        // Only the router's own timer can deliver this.
        assert!(matches!(output.recv(), Ok(WorkerInput::Edge(e)) if e.event == PttEvent::Up));
        drop(tx);
        assert!(output.recv().is_err());
    }

    #[test]
    fn a_double_tap_while_busy_starts_nothing() {
        let (_producer, tx, output, run) = hands_free_route();
        assert!(run.start_cycle());
        tap(&tx);
        tap(&tx);
        tx.send(DictationInput::Escape).unwrap();
        drop(tx);
        assert!(output.recv().is_err());
    }
}
