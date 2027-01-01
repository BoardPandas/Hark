//! Editing the selected text by voice: read the selection, hear what to do with
//! it, ask the text provider, paste the answer over the selection.
//!
//! Every failure leaves the selection as it was, so there is no fallback text
//! to insert and nothing to keep: the user can select and say it again. The
//! text never reaches history, stats or a log line.

use super::hear::{assemble, hear, Hold};
use super::shape::corrected_text;
use super::Worker;
use crate::events::{FailStage, PipelineEvent};
use crate::state::{advance, Event, PipelineState};
use crate::stream::LiveTurn;
use hark_inject::{InjectError, InjectSettings};
use hark_voice::{SummaryError, MAX_SELECTION_CHARS};
use std::time::Instant;

/// `(instruction, selection)` to the new text, or `None` when the instruction
/// did not say what to do.
pub(crate) type Editor = Box<dyn Fn(&str, &str) -> Result<Option<String>, SummaryError> + Send>;

/// The app the user is editing in, as far as an edit touches it.
pub(super) trait EditTarget {
    /// Its name, when the system says.
    fn app(&mut self) -> Option<String>;
    fn copy(&mut self, settings: &InjectSettings) -> Result<Option<String>, InjectError>;
    fn paste(&mut self, text: &str, settings: &InjectSettings) -> Result<(), InjectError>;
}

pub(super) struct FocusedApp;

impl EditTarget for FocusedApp {
    fn app(&mut self) -> Option<String> {
        crate::foreground::current_app()
    }
    fn copy(&mut self, settings: &InjectSettings) -> Result<Option<String>, InjectError> {
        hark_inject::copy_selection(settings)
    }
    fn paste(&mut self, text: &str, settings: &InjectSettings) -> Result<(), InjectError> {
        hark_inject::inject(text, settings)
    }
}

/// Always returns the state after the edit, which is Idle. Every exit reports
/// its outcome on the events channel, except a retired run's.
pub(super) fn edit_selection(
    worker: &mut Worker,
    hold: Hold,
    state: PipelineState,
    live: LiveTurn,
    target: &mut impl EditTarget,
) -> PipelineState {
    match run(worker, hold, live, target) {
        Ok(Some(text)) => {
            let _ = worker.events.send(PipelineEvent::Edited { text });
        }
        Ok(None) => {}
        Err((stage, detail)) => {
            let _ = worker.events.send(PipelineEvent::Failed { stage, detail });
        }
    }
    advance(state, Event::Aborted).0
}

/// The text now in place of the selection. `Ok(None)` when the run was retired
/// partway.
fn run(
    worker: &mut Worker,
    hold: Hold,
    live: LiveTurn,
    target: &mut impl EditTarget,
) -> Result<Option<String>, (FailStage, String)> {
    let released = Instant::now();
    let failed = |detail: String| (FailStage::Edit, detail);
    // Before the microphone is asked or the clipboard borrowed: nothing the
    // user said could make this work.
    if let Err(why) = &worker.editor {
        return Err(failed(why.clone()));
    }
    let clip = assemble(worker, hold)?;

    // The selection first. Nothing selected is the common mistake, and finding
    // it out here costs no transcription.
    let app = target.app();
    let copied = match worker.control.inject(|| target.copy(&worker.inject)) {
        None => return Ok(None),
        Some(copied) => copied.map_err(|e| {
            log::error!("edit: {e}");
            failed(e.to_string())
        })?,
    };
    let Some(selection) = copied.filter(|text| !text.trim().is_empty()) else {
        log::info!("edit: no text selected; none sent");
        return Err((FailStage::NothingSelected, "no text is selected".into()));
    };
    let chars = selection.chars().count();
    if chars > MAX_SELECTION_CHARS {
        return Err(failed(format!(
            "the selection is {chars} characters long; the most is {MAX_SELECTION_CHARS}"
        )));
    }

    let heard = match hear(worker, hold, &clip, live) {
        Ok(Some(heard)) => heard,
        Ok(None) => return Ok(None),
        // The clip is not held for a retry: by then the selection is gone.
        Err(e) => {
            log::error!("transcription failed: {e}");
            return Err(failed(e.to_string()));
        }
    };
    let (instruction, _) = corrected_text(&worker.corrector, &heard.transcript.text);
    if instruction.trim().is_empty() {
        return Err((
            FailStage::EmptyTranscript,
            "the provider returned an empty transcript".into(),
        ));
    }

    let asked = Instant::now();
    let edited = match &worker.editor {
        Ok(editor) => editor(&instruction, &selection),
        Err(why) => return Err(failed(why.clone())),
    };
    if worker.control.is_cancelled() {
        return Ok(None);
    }
    let edited = edited.map_err(|e| {
        log::error!("edit failed: {e}");
        failed(e.to_string())
    })?;
    let Some(text) = edited else {
        log::info!("edit: the provider found no instruction in what was said");
        return Err(failed("Hark did not understand what to change".into()));
    };
    log::info!(
        "edit: {chars}->{} chars, request {} ms",
        text.chars().count(),
        asked.elapsed().as_millis()
    );

    // Seconds have passed. Pasting into an app the user has since switched to
    // would insert the text there and leave the selection as it was.
    let now = target.app();
    if app.is_some() && now.is_some() && app != now {
        log::info!("edit: another app is in front; not pasted");
        worker.last_text.set(Some(text));
        return Err(failed(
            "you switched apps, so it was not pasted; the paste-last shortcut inserts it".into(),
        ));
    }
    let pasted = worker.control.inject(|| {
        worker.last_text.set(Some(text.clone()));
        target.paste(&text, &worker.inject)
    });
    match pasted {
        None => Ok(None),
        Some(Ok(())) => {
            log::info!(
                "edit pasted: release-to-paste {} ms",
                released.elapsed().as_millis()
            );
            Ok(Some(text))
        }
        Some(Err(e)) => {
            log::error!("pasting the edit failed: {e}");
            Err((FailStage::Inject, e.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::held_tests::{drain, rig, words, Rig};
    use super::*;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    /// The focused app: what is selected, and everything done to it in order.
    #[derive(Default)]
    struct App {
        apps: Vec<&'static str>,
        selected: Option<&'static str>,
        copies: u32,
        pasted: Vec<String>,
        paste_fails: bool,
    }

    impl EditTarget for App {
        fn app(&mut self) -> Option<String> {
            (!self.apps.is_empty()).then(|| self.apps.remove(0).to_string())
        }
        fn copy(&mut self, _: &InjectSettings) -> Result<Option<String>, InjectError> {
            self.copies += 1;
            Ok(self.selected.map(str::to_string))
        }
        fn paste(&mut self, text: &str, _: &InjectSettings) -> Result<(), InjectError> {
            if self.paste_fails {
                return Err(InjectError::Typing("no focus".into()));
            }
            self.pasted.push(text.to_string());
            Ok(())
        }
    }

    fn selected(text: &'static str) -> App {
        App {
            selected: Some(text),
            ..App::default()
        }
    }

    type Asked = Arc<Mutex<Vec<(String, String)>>>;

    fn editing(mut rig: Rig, answer: fn() -> Result<Option<String>, SummaryError>) -> (Rig, Asked) {
        let asked = Asked::default();
        let log = asked.clone();
        rig.worker.editor = Ok(Box::new(move |instruction, selection| {
            log.lock()
                .unwrap()
                .push((instruction.to_string(), selection.to_string()));
            answer()
        }));
        (rig, asked)
    }

    fn shorter() -> Result<Option<String>, SummaryError> {
        Ok(Some("Shorter.".into()))
    }

    /// One edit of the 1 s clip the helper worker's ring holds.
    fn edit_once(rig: &mut Rig, app: &mut App) -> Vec<PipelineEvent> {
        let hold = Hold {
            down_abs: 16_000,
            up_abs: 32_000,
        };
        let state = PipelineState::Transcribing;
        let after = edit_selection(&mut rig.worker, hold, state, LiveTurn::default(), app);
        assert_eq!(after, PipelineState::Idle);
        drain(&rig.events)
    }

    fn failure(events: &[PipelineEvent]) -> (FailStage, &str) {
        match events {
            [PipelineEvent::Failed { stage, detail }] => (*stage, detail),
            _ => panic!("expected exactly one failure"),
        }
    }

    #[test]
    fn the_selection_is_replaced_and_no_dictation_is_recorded() {
        let (mut rig, asked) = editing(rig(vec![words("make this shorter")]), shorter);
        let mut app = selected("A rather long sentence.");
        app.apps = vec!["word", "word"];
        let events = edit_once(&mut rig, &mut app);
        assert!(matches!(&events[..], [PipelineEvent::Edited { text }] if text == "Shorter."));
        assert_eq!(app.pasted, ["Shorter."]);
        assert_eq!(
            *asked.lock().unwrap(),
            [(
                "make this shorter".to_string(),
                "A rather long sentence.".to_string()
            )]
        );
        assert_eq!(rig.worker.last_text.get().as_deref(), Some("Shorter."));
    }

    #[test]
    fn nothing_selected_costs_no_request() {
        for app in [App::default(), selected(" \r\n")] {
            let (mut rig, asked) = editing(rig(vec![]), shorter);
            let mut app = app;
            let events = edit_once(&mut rig, &mut app);
            assert_eq!(failure(&events).0, FailStage::NothingSelected);
            assert_eq!(rig.provider_calls.load(Ordering::Relaxed), 0);
            assert!(asked.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn without_a_text_provider_the_clipboard_is_never_touched() {
        let mut rig = rig(vec![]);
        rig.worker.editor = Err("no key is saved".into());
        let mut app = selected("text");
        let events = edit_once(&mut rig, &mut app);
        assert_eq!(failure(&events), (FailStage::Edit, "no key is saved"));
        assert_eq!(app.copies, 0);
    }

    #[test]
    fn too_long_a_selection_is_refused_before_anything_is_sent() {
        let (mut rig, asked) = editing(rig(vec![]), shorter);
        let long: &'static str = "é".repeat(MAX_SELECTION_CHARS + 1).leak();
        let events = edit_once(&mut rig, &mut selected(long));
        let (stage, detail) = failure(&events);
        assert_eq!(stage, FailStage::Edit);
        assert!(detail.contains("12001"), "{detail}");
        assert_eq!(rig.provider_calls.load(Ordering::Relaxed), 0);
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn a_failed_edit_leaves_the_selection_alone() {
        fn refused() -> Result<Option<String>, SummaryError> {
            Err(SummaryError::Timeout {
                provider: "test".into(),
                configured_ms: 1,
            })
        }
        for answer in [refused, || Ok(None)] {
            let (mut rig, _) = editing(rig(vec![words("hello there")]), answer);
            let mut app = selected("text");
            let events = edit_once(&mut rig, &mut app);
            assert_eq!(failure(&events).0, FailStage::Edit);
            assert!(app.pasted.is_empty());
            assert_eq!(rig.worker.last_text.get(), None);
        }
    }

    #[test]
    fn a_failed_transcription_keeps_no_clip_to_retry() {
        let (mut rig, asked) =
            editing(rig(vec![super::super::held_tests::auth_failure()]), shorter);
        let events = edit_once(&mut rig, &mut selected("text"));
        assert_eq!(failure(&events).0, FailStage::Edit, "nothing to retry");
        assert!(rig.worker.held.is_none());
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn text_is_never_pasted_into_an_app_the_user_switched_to() {
        let (mut edited, _) = editing(rig(vec![words("shorter")]), shorter);
        let mut app = selected("text");
        app.apps = vec!["word", "slack"];
        let events = edit_once(&mut edited, &mut app);
        assert_eq!(failure(&events).0, FailStage::Edit);
        assert!(app.pasted.is_empty());
        assert_eq!(edited.worker.last_text.get().as_deref(), Some("Shorter."));

        // Not knowing is no evidence of a switch.
        let (mut unknown, _) = editing(rig(vec![words("shorter")]), shorter);
        let mut app = selected("text");
        app.apps = vec!["word"];
        edit_once(&mut unknown, &mut app);
        assert_eq!(app.pasted, ["Shorter."]);
    }

    #[test]
    fn a_failed_paste_can_still_be_inserted_with_paste_last() {
        let (mut rig, _) = editing(rig(vec![words("shorter")]), shorter);
        let mut app = selected("text");
        app.paste_fails = true;
        let events = edit_once(&mut rig, &mut app);
        assert_eq!(failure(&events).0, FailStage::Inject);
        assert_eq!(rig.worker.last_text.get().as_deref(), Some("Shorter."));
    }

    #[test]
    fn the_worker_runs_an_edit_hold_as_an_edit_and_then_dictates_again() {
        use super::super::run as run_worker;
        use crate::input::{Edge, Purpose, WorkerInput};
        use hark_hotkey::PttEvent;

        // No text provider, so the hold ends before it reaches a real app.
        let mut rig = rig(vec![]);
        rig.worker.editor = Err("no key is saved".into());
        let control = rig.worker.control.clone();
        let (input, rx) = std::sync::mpsc::channel();
        for (purpose, up_abs) in [(Purpose::Edit, 32_000), (Purpose::Dictate, 16_001)] {
            for (event, at_abs) in [(PttEvent::Down, 16_000), (PttEvent::Up, up_abs)] {
                input
                    .send(WorkerInput::Edge(Edge {
                        event,
                        at_abs,
                        purpose,
                    }))
                    .unwrap();
            }
        }
        drop(input);
        assert!(control.start_cycle());
        run_worker(rig.worker, rx);
        assert!(!control.has_active_cycle());
        let stages: Vec<_> = rig
            .events
            .try_iter()
            .filter_map(|event| match event {
                PipelineEvent::Failed { stage, .. } => Some(stage),
                _ => None,
            })
            .collect();
        assert_eq!(stages, [FailStage::Edit, FailStage::GatedTooShort]);
    }

    #[test]
    fn a_retired_run_neither_copies_nor_pastes() {
        let (mut rig, _) = editing(rig(vec![]), shorter);
        rig.worker.control.cancel();
        let mut app = selected("text");
        assert!(edit_once(&mut rig, &mut app).is_empty());
        assert_eq!((app.copies, app.pasted.len()), (0, 0));
    }
}
