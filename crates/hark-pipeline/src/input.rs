//! Observe hotkey edges while transcription blocks on another worker.
//! Admission covers the entire hold and completion, including queued edges.
use crate::lifecycle::RunControl;
use hark_audio::ring::Consumer;
use hark_hotkey::PttEvent;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;

/// Ordered inputs arriving from the hotkey listener for the dictation worker.
/// Keeping push-to-talk edges and `PasteLast` on one FIFO channel guarantees
/// a `PttEvent::Cancel` emitted on key-down is always processed before the
/// `PasteLast` emitted on key-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationInput {
    Ptt(PttEvent),
    PasteLast,
}

pub(crate) struct Edge {
    pub event: PttEvent,
    pub at_abs: u64,
}

/// Everything the worker thread blocks on: an admitted push-to-talk edge, a
/// paste-last trigger from the hotkey listener, or a request from the UI about
/// the held clip / last text. One merged channel, because std's `mpsc` has no
/// select and the worker must wake for either.
pub(crate) enum WorkerInput {
    Edge(Edge),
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
        accepted.then_some(Edge { event, at_abs })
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
    run: Arc<RunControl>,
) -> std::io::Result<(Receiver<WorkerInput>, Sender<WorkerInput>)> {
    let (tx, rx) = mpsc::channel();
    let commands = tx.clone();
    std::thread::Builder::new()
        .name("hark-dictation-input".into())
        .spawn(move || {
            let mut admission = Admission::default();
            for item in input {
                if run.is_cancelled() {
                    break;
                }
                let out = match item {
                    DictationInput::Ptt(event) => admission
                        .observe(event, clock.total_written(), &run)
                        .map(WorkerInput::Edge),
                    DictationInput::PasteLast => admission.paste_last(&run),
                };
                if let Some(msg) = out {
                    if tx.send(msg).is_err() {
                        break;
                    }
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
        let (output, commands) = route(input, consumer, run.clone()).unwrap();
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
        let (output, commands) = route(input, consumer, run.clone()).unwrap();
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
}
