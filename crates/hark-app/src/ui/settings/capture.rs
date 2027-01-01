//! "Record a shortcut" state for the push-to-talk, paste-last and edit fields.
//! egui's high-level input cannot tell left from right modifiers and does not
//! reliably see the Win key, so recording watches real key edges from the
//! platform hook.
//!
//! It rides the *pipeline's* hook rather than installing one of its own. A
//! second `WH_KEYBOARD_LL` hook installs, reports itself alive and pumps
//! messages, yet is never called on real hardware, while the push-to-talk hook
//! — same code, same thread shape — delivers every key; a build that logged
//! both showed the capture hook installed for 51 seconds without a single
//! callback while dictation through the other hook worked in the same session.
//! Tapping the working hook sidesteps that whole question, and costs one
//! relaxed atomic load per key event.
//!
//! Installing a hook is still the fallback for the one case with nothing to
//! tap: a stopped listener (for instance after a config error).

use crate::pipeline::PipelineController;
use egui::Context;
use hark_hotkey::{
    CaptureBuffer, CaptureCounts, CaptureEvent, CaptureTap, ListenerHandle, Rejected,
};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

/// Which shortcut field in Settings -> Audio & shortcut is being edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTarget {
    PushToTalk,
    PasteLast,
    EditSelection,
}

/// Where the raw key edges are coming from.
enum Source {
    /// The pipeline's own listener, tapped in place. Nothing was started and
    /// nothing needs stopping; dictation keeps working the instant we disarm.
    /// The edges are drained through the pipeline, because the receiver stays
    /// with the listener that owns it — handing it back and forth let a restart
    /// mid-recording poison the next listener with a dead channel.
    Tap(Arc<CaptureTap>),
    /// A hook of our own, because the pipeline is stopped. Dropping the handle
    /// posts WM_QUIT to the hook thread, which unhooks and exits.
    OwnHook {
        handle: ListenerHandle,
        edges: Receiver<CaptureEvent>,
    },
}

/// An in-progress recording: which field it targets, the edge source, and the
/// chord being built.
struct Recording {
    target: CaptureTarget,
    source: Source,
    buffer: CaptureBuffer,
}

impl Recording {
    /// Feed every pending edge to the buffer. `Some(chord)` once one completes.
    fn poll(&mut self, pipeline: &PipelineController) -> Option<String> {
        let mut done = None;
        let buffer = &mut self.buffer;
        let mut feed = |edge: CaptureEvent| {
            if done.is_none() {
                if let Some(chord) = buffer.on_event(edge.key, edge.down) {
                    done = Some(chord.to_string());
                }
            }
        };
        match &self.source {
            Source::Tap(_) => pipeline.drain_capture(feed),
            Source::OwnHook { edges, .. } => {
                while let Ok(edge) = edges.try_recv() {
                    feed(edge);
                }
            }
        }
        done
    }

    /// Edges each source has contributed. The split is the point: a recording
    /// that only completes because the scanner filled gaps is a hook that is
    /// dropping events, and that is visible here rather than needing a log.
    fn counts(&self) -> CaptureCounts {
        match &self.source {
            Source::Tap(tap) => tap.counts(),
            Source::OwnHook { handle, .. } => handle.capture_counts(),
        }
    }

    fn is_alive(&self) -> bool {
        match &self.source {
            Source::Tap(tap) => tap.is_alive(),
            Source::OwnHook { handle, .. } => handle.is_alive(),
        }
    }
}

/// Cross-frame shortcut recording state for Settings -> Audio & shortcut.
#[derive(Default)]
pub struct HotkeyCapture {
    recording: Option<Recording>,
    /// Shown on the target that hit the notice; e.g. "Recording isn't available here yet".
    notice: Option<(CaptureTarget, String)>,
    /// Whether the typed-chord escape hatch is showing per shortcut field.
    typing_ptt: bool,
    typing_paste_last: bool,
    typing_edit: bool,
}

impl HotkeyCapture {
    pub fn recording_target(&self) -> Option<CaptureTarget> {
        self.recording.as_ref().map(|r| r.target)
    }

    pub fn notice_for(&self, target: CaptureTarget) -> Option<&str> {
        self.notice
            .as_ref()
            .filter(|(t, _)| *t == target)
            .map(|(_, msg)| msg.as_str())
    }

    /// Is the typed-chord fallback showing for `target`? Always true where the
    /// platform cannot record, so there is never a state with no way to set a
    /// shortcut.
    pub fn typing(&self, target: CaptureTarget) -> bool {
        let flag = match target {
            CaptureTarget::PushToTalk => self.typing_ptt,
            CaptureTarget::PasteLast => self.typing_paste_last,
            CaptureTarget::EditSelection => self.typing_edit,
        };
        flag || !hark_hotkey::capture_supported()
    }

    pub fn toggle_typing(&mut self, target: CaptureTarget) {
        let typing = self.typing_mut(target);
        *typing = !*typing;
        if self.notice.as_ref().is_some_and(|(t, _)| *t == target) {
            self.notice = None;
        }
    }

    fn typing_mut(&mut self, target: CaptureTarget) -> &mut bool {
        match target {
            CaptureTarget::PushToTalk => &mut self.typing_ptt,
            CaptureTarget::PasteLast => &mut self.typing_paste_last,
            CaptureTarget::EditSelection => &mut self.typing_edit,
        }
    }

    /// Start recording for `target`. Cancels any existing recording first.
    /// Taps the running listener when there is one; otherwise installs a
    /// capture-only hook.
    pub fn begin(
        &mut self,
        target: CaptureTarget,
        ctx: &Context,
        pipeline: &mut PipelineController,
    ) {
        self.cancel(pipeline);
        let buffer = match target {
            CaptureTarget::PushToTalk => CaptureBuffer::new(),
            CaptureTarget::PasteLast => CaptureBuffer::for_paste_last(),
            CaptureTarget::EditSelection => CaptureBuffer::for_edit(),
        };
        if let Some(tap) = pipeline.arm_capture() {
            log::info!("shortcut recording ({target:?}): tapping the live push-to-talk hook");
            self.recording = Some(Recording {
                target,
                source: Source::Tap(tap),
                buffer,
            });
            self.notice = None;
            return;
        }

        log::info!(
            "shortcut recording ({target:?}): pipeline is stopped, installing a capture hook"
        );
        let (hook_tx, hook_rx) = mpsc::channel();
        match hark_hotkey::spawn_capture(hook_tx) {
            Ok(handle) => {
                self.recording = Some(Recording {
                    target,
                    source: Source::OwnHook {
                        handle,
                        edges: hook_rx,
                    },
                    buffer,
                });
                self.notice = None;
                // Nothing wakes the UI for us on this path, and the recording
                // box repaints on a slow tick; a keypress with Hark focused
                // also wakes winit, so this is a backstop, not the mechanism.
                ctx.request_repaint();
            }
            Err(e) => {
                self.notice = Some((target, format!("Can't record a shortcut here: {e}")));
                *self.typing_mut(target) = true;
            }
        }
    }

    /// Stop recording without setting a chord.
    pub fn cancel(&mut self, pipeline: &mut PipelineController) {
        if let Some(rec) = self.recording.take() {
            self.release(rec, pipeline);
        }
    }

    /// Drain edges and pass a completed chord to `apply`. If the hook dies,
    /// stop recording and display the reason.
    pub fn poll_with(&mut self, pipeline: &mut PipelineController, apply: impl FnOnce(String)) {
        let Some(rec) = self.recording.as_mut() else {
            return;
        };
        // A settings save or tray voice change can replace the listener
        // between frames. Neither drain nor disarm the new listener here.
        if matches!(&rec.source, Source::Tap(tap) if tap.retired()) {
            self.notice = Some((
                rec.target,
                "The shortcut listener restarted. Try recording the shortcut again.".into(),
            ));
            self.recording = None;
            return;
        }
        if let Some(chord) = rec.poll(pipeline) {
            let c = rec.counts();
            log::info!(
                "shortcut recorded: {} edges from the hook, {} from the scanner",
                c.hook,
                c.polled
            );
            apply(chord);
            let rec = self.recording.take().expect("checked just above");
            self.release(rec, pipeline);
            return;
        }
        if !rec.is_alive() {
            log::warn!("shortcut recording ended: the keyboard hook stopped on its own");
            let target = rec.target;
            let msg = if cfg!(target_os = "linux") {
                "Recording stopped: Hark lost its connection to the keyboard.".to_string()
            } else {
                "Recording stopped: the system disconnected Hark's keyboard hook.".to_string()
            };
            self.notice = Some((target, msg));
            *self.typing_mut(target) = true;
            let rec = self.recording.take().expect("checked just above");
            self.release(rec, pipeline);
        }
    }

    /// Give the key stream back to the chord tracker; an owned hook just drops.
    fn release(&mut self, rec: Recording, pipeline: &PipelineController) {
        if matches!(rec.source, Source::Tap(tap) if !tap.retired()) {
            pipeline.disarm_capture();
        }
    }

    /// Live "Left Ctrl + Left Win" of the keys held so far, for the prompt.
    pub fn held_display(&self) -> String {
        let Some(rec) = &self.recording else {
            return String::new();
        };
        rec.buffer
            .held()
            .iter()
            .map(|k| k.label())
            .collect::<Vec<_>>()
            .join(" + ")
    }

    /// Key edges each source has reported since recording began.
    pub fn counts(&self) -> CaptureCounts {
        self.recording
            .as_ref()
            .map_or(CaptureCounts { hook: 0, polled: 0 }, |r| r.counts())
    }

    /// Why the last combination the user let go of was turned down, if it was.
    /// Recording carries on, so they can simply try another one.
    pub fn rejected(&self) -> Option<Rejected> {
        self.recording.as_ref().and_then(|r| r.buffer.rejected())
    }

    /// What else the keys currently held already do, if anything well-known
    /// does. Live while the user holds them, so they learn the combination is
    /// spoken for BEFORE they let go and set it.
    pub fn held_collision(&self) -> Option<&'static hark_hotkey::KnownShortcut> {
        let rec = self.recording.as_ref()?;
        let held = rec.buffer.held();
        if held.is_empty() {
            return None;
        }
        let known = hark_hotkey::known::lookup(held)?;
        if rec.target == CaptureTarget::PasteLast && is_suppressed_windows_paste_known(known) {
            return None;
        }
        Some(known)
    }
}

/// On Windows, Hark suppresses the `V` keydown when `LCtrl+LWin+V` engages so
/// Windows 11's Quick Settings Sound Output flyout does not open and steal
/// focus. Skip warning the user about that collision for the paste-last field.
pub(crate) fn is_suppressed_windows_paste_known(known: &hark_hotkey::KnownShortcut) -> bool {
    cfg!(windows) && known.chord == "Win+Ctrl+V"
}
