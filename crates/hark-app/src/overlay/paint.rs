use super::{feedback::State, Feedback};
use crate::theme;
use hark_pipeline::LevelMeter;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(super) fn paint(
    ui: &mut egui::Ui,
    meter: &LevelMeter,
    recording: &AtomicBool,
    feedback: &Feedback,
    monitor: Option<egui::Rect>,
    wayland: bool,
) {
    let ctx = ui.ctx();
    #[cfg(target_os = "linux")]
    if super::wayland::reject_focus(ctx) {
        return;
    }
    // Shape the persistent window while hidden, before revealing it. Preserve
    // the nonactivating native path: insertion still targets the user's app.
    #[cfg(windows)]
    super::shape_to_capsule();
    let state = feedback.state(recording.load(Ordering::Relaxed));
    #[cfg(windows)]
    keep_on_top(ctx, state);
    // A settings save can swap feedback under a visible window. Conversely,
    // the same id can be reused for a new window after the pipeline stopped.
    let first_pass = ctx.cumulative_pass_nr() == 0;
    let was_shown = ctx.data_mut(|data| {
        let shown = data.get_temp_mut_or_default::<bool>(egui::Id::unique("hark_overlay_shown"));
        std::mem::replace(shown, state != State::Hidden)
    }) && !first_pass;
    if state == State::Hidden {
        #[cfg(target_os = "macos")]
        crate::macos::overlay_visible(super::TITLE, false);
        // On Wayland the root must retire the surface, even if the feedback
        // ended between registration and the child's first pass.
        if was_shown || (wayland && first_pass) {
            #[cfg(not(target_os = "macos"))]
            if !wayland {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        return;
    }
    ctx.request_repaint_after_for(Duration::from_millis(100), egui::ViewportId::ROOT);
    if !wayland {
        super::place(ctx, monitor);
        #[cfg(target_os = "macos")]
        crate::macos::overlay_visible(super::TITLE, true);
        // Each command also requests an immediate repaint, bypassing the timer.
        #[cfg(not(target_os = "macos"))]
        if !was_shown {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
    }
    let animated = ui.style().animation_time > 0.0;
    let moving = matches!(
        state,
        State::Listening | State::HandsFree | State::Processing | State::LoadingModel
    );
    ctx.request_repaint_after(Duration::from_millis(if animated && moving {
        33
    } else {
        100
    }));
    let time = if animated {
        ui.input(|i| i.time) as f32
    } else {
        0.0
    };
    let painter = ui.painter();
    let rect = ui.max_rect();
    let corner = egui::CornerRadius::same((rect.height() / 2.0) as u8);
    painter.rect_filled(rect, corner, theme::OVERLAY_PILL_FILL);
    painter.rect_stroke(
        rect,
        corner,
        egui::Stroke::new(1.0, theme::OVERLAY_PILL_STROKE),
        egui::StrokeKind::Inside,
    );
    // A restrained light-catching upper edge gives the floating pill depth.
    painter.hline(
        rect.left() + rect.height() / 2.0..=rect.right() - rect.height() / 2.0,
        rect.top() + 1.0,
        egui::Stroke::new(1.0, theme::OVERLAY_HIGHLIGHT),
    );
    let origin = egui::pos2(rect.left() + theme::OVERLAY_INSET, rect.center().y);
    let (icon, color) = match state {
        State::Inserted | State::Edited => (theme::icons::CHECK, theme::SUCCESS),
        State::Quiet => (theme::icons::MICROPHONE, theme::WARNING),
        State::NothingSelected => (theme::icons::PENCIL_SIMPLE, theme::WARNING),
        State::AudioError
        | State::ProviderError
        | State::InsertError
        | State::EditFailed
        | State::NotPasted
        | State::TranscriptionHeld => (theme::icons::WARNING, theme::DANGER),
        _ => (theme::icons::CIRCLE_NOTCH, theme::OVERLAY_ACCENT),
    };
    if matches!(state, State::Listening | State::HandsFree) {
        // Smooth on the scheduled ticks. egui's animation helper requests an
        // immediate repaint whenever the microphone level changes.
        let target = (meter.level().sqrt() * 1.25).clamp(0.0, 1.0);
        let weight = if animated && was_shown {
            ui.input(|i| egui::emath::exponential_smooth_factor(0.9, 0.09, i.unstable_dt))
        } else {
            1.0
        };
        let amp = ctx.data_mut(|data| {
            let amp = data.get_temp_mut_or(egui::Id::unique("hark_overlay_amp"), target);
            *amp = egui::lerp(*amp..=target, weight);
            *amp
        });
        for index in 0..5 {
            let phase = (time * 5.0 + index as f32 * 1.2).sin().abs();
            let height = theme::OVERLAY_WAVE_WIDTH
                + theme::OVERLAY_WAVE_HEIGHT * amp * (0.45 + phase * 0.55);
            let bar = egui::Rect::from_center_size(
                egui::pos2(
                    origin.x + index as f32 * (theme::OVERLAY_WAVE_WIDTH + theme::OVERLAY_WAVE_GAP),
                    origin.y,
                ),
                egui::vec2(theme::OVERLAY_WAVE_WIDTH, height),
            );
            painter.rect_filled(bar, theme::OVERLAY_WAVE_WIDTH / 2.0, color);
        }
    } else if matches!(state, State::Processing | State::LoadingModel) {
        let center = origin + egui::vec2(theme::OVERLAY_WAVE_HEIGHT / 2.0, 0.0);
        let points = (0..=24)
            .map(|index| {
                let angle = time * 3.0 + index as f32 / 24.0 * std::f32::consts::TAU * 0.75;
                center + egui::vec2(angle.cos(), angle.sin()) * (theme::OVERLAY_ICON_SIZE / 2.0)
            })
            .collect();
        painter.add(egui::Shape::line(
            points,
            egui::Stroke::new(theme::OVERLAY_SPINNER_STROKE, color),
        ));
    } else {
        painter.text(
            origin + egui::vec2(theme::OVERLAY_WAVE_HEIGHT / 2.0, 0.0),
            egui::Align2::CENTER_CENTER,
            icon,
            egui::FontId::new(theme::OVERLAY_ICON_SIZE, theme::icon()),
            color,
        );
    }
    painter.text(
        origin + egui::vec2(theme::OVERLAY_LABEL_OFFSET, 0.0),
        egui::Align2::LEFT_CENTER,
        state.label(),
        egui::FontId::proportional(theme::OVERLAY_FONT),
        theme::OVERLAY_TEXT,
    );
}

/// Reclaim the topmost band on reveal and once a second while showing. The
/// existing animation/feedback ticks drive this; a hidden pill stays asleep.
#[cfg(any(windows, test))]
fn raise_due(ctx: &egui::Context, state: State, now: std::time::Instant) -> bool {
    let id = egui::Id::unique("hark_overlay_last_raise");
    ctx.data_mut(|data| {
        if state == State::Hidden {
            data.remove::<std::time::Instant>(id);
            return false;
        }
        if data
            .get_temp::<std::time::Instant>(id)
            .is_some_and(|last| now.duration_since(last) < Duration::from_secs(1))
        {
            return false;
        }
        data.insert_temp(id, now);
        true
    })
}

#[cfg(windows)]
fn keep_on_top(ctx: &egui::Context, state: State) {
    if raise_due(ctx, state, std::time::Instant::now()) {
        raise(&super::WIN_TITLE, "recording overlay");
    }
}

#[cfg(windows)]
pub(crate) fn find_window(
    title: &windows::core::HSTRING,
) -> Option<windows::Win32::Foundation::HWND> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

    // SAFETY: the title is null-terminated and lives through the call.
    // windows-rs returns an error for an invalid handle.
    unsafe { FindWindowW(PCWSTR::null(), title) }.ok()
}

/// Winit caches the always-on-top flag, so repeating the same WindowLevel
/// command cannot restore the z-order after another topmost window opens.
#[cfg(windows)]
pub(crate) fn raise(title: &windows::core::HSTRING, label: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    };

    let Some(hwnd) = find_window(title) else {
        return;
    };
    // SAFETY: a validated window handle, with geometry and keyboard focus
    // preserved. No egui data guard is held: SetWindowPos sends synchronous
    // window messages on this UI thread.
    if let Err(error) = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    } {
        log::warn!("{label}: could not be kept on top ({error})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn all_visible_feedback_reclaims_topmost_without_raising_every_frame() {
        for state in [
            State::Listening,
            State::HandsFree,
            State::Processing,
            State::LoadingModel,
            State::Inserted,
            State::AudioError,
            State::ProviderError,
            State::InsertError,
            State::NotPasted,
            State::TranscriptionHeld,
            State::Quiet,
            State::Edited,
            State::NothingSelected,
            State::EditFailed,
        ] {
            let ctx = egui::Context::default();
            let now = Instant::now();
            assert!(raise_due(&ctx, state, now));
            for millis in [0, 33, 100, 999] {
                assert!(!raise_due(&ctx, state, now + Duration::from_millis(millis)));
            }
            assert!(raise_due(&ctx, state, now + Duration::from_secs(1)));
            assert!(!raise_due(&ctx, state, now + Duration::from_millis(1_033)));
            assert!(raise_due(&ctx, state, now + Duration::from_secs(2)));
        }
    }

    #[test]
    fn hidden_overlay_never_raises_and_next_dictation_raises_immediately() {
        let ctx = egui::Context::default();
        let now = Instant::now();
        assert!(!raise_due(&ctx, State::Hidden, now));
        assert!(raise_due(&ctx, State::Listening, now));
        assert!(!raise_due(
            &ctx,
            State::Hidden,
            now + Duration::from_millis(10)
        ));
        assert!(raise_due(
            &ctx,
            State::Listening,
            now + Duration::from_millis(20)
        ));
    }
}

/// The pill's own viewport, driven headlessly. Not on macOS: there AppKit
/// shows and hides the window, and it refuses calls off the main thread.
#[cfg(all(test, not(target_os = "macos")))]
mod visibility_tests {
    use super::*;
    use egui::{ViewportCommand, ViewportId};
    use hark_pipeline::PipelineEvent;
    use std::sync::{Arc, Mutex};

    struct Rig {
        ctx: egui::Context,
        repaints: Arc<Mutex<Vec<(ViewportId, Duration)>>>,
    }

    /// What one pass of the pill asked for.
    #[derive(Debug, PartialEq)]
    struct Pass {
        commands: Vec<ViewportCommand>,
        root_wakes: usize,
        own_wakes: Vec<Duration>,
    }

    const NOTHING: Pass = Pass {
        commands: vec![],
        root_wakes: 0,
        own_wakes: vec![],
    };

    impl Rig {
        fn new() -> Self {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let repaints = Arc::new(Mutex::new(Vec::new()));
            let seen = repaints.clone();
            ctx.set_repaint_observer(move |info| {
                seen.lock().unwrap().push((info.viewport_id, info.delay));
            });
            let rig = Rig { ctx, repaints };
            // egui settles its fonts and theme on the first passes.
            for _ in 0..3 {
                rig.pass(&Feedback::new());
            }
            rig
        }

        fn pass(&self, feedback: &Feedback) -> Pass {
            self.pass_with_level(feedback, None)
        }

        fn pass_with_level(&self, feedback: &Feedback, level: Option<f32>) -> Pass {
            let id = crate::overlay::viewport_id();
            let mut input = egui::RawInput {
                viewport_id: id,
                ..Default::default()
            };
            input.viewports.insert(id, Default::default());
            self.repaints.lock().unwrap().clear();
            let meter = LevelMeter::new();
            let recording = AtomicBool::new(level.is_some());
            if let Some(level) = level {
                meter.observe(&[level]);
            }
            let mut output = self.ctx.run_ui(input, |ui| {
                paint(ui, &meter, &recording, feedback, None, false)
            });
            // No renderer consumes the font atlas here.
            output.textures_delta.clear();
            let repaints = self.repaints.lock().unwrap();
            let wakes = |of| {
                repaints
                    .iter()
                    .filter_map(move |&(id, delay)| (id == of).then_some(delay))
            };
            Pass {
                commands: output.viewport_output[&id].commands.clone(),
                root_wakes: wakes(ViewportId::ROOT).count(),
                own_wakes: wakes(id).collect(),
            }
        }

        fn assert_visible(&self, feedback: &Feedback, reveal: bool) {
            let pass = self.pass(feedback);
            assert_eq!(
                pass.commands
                    .iter()
                    .find(|c| matches!(c, ViewportCommand::Visible(_))),
                reveal.then_some(&ViewportCommand::Visible(true)),
            );
            assert!(
                pass.root_wakes > 0 && !pass.own_wakes.is_empty(),
                "{pass:?}"
            );
        }

        /// One hide command and one root wake, then nothing at all.
        fn assert_hides_once(&self, feedback: &Feedback) {
            let pass = self.pass(feedback);
            assert_eq!(pass.commands, [ViewportCommand::Visible(false)]);
            assert_eq!(pass.root_wakes, 1);
            for _ in 0..3 {
                assert_eq!(self.pass(feedback), NOTHING);
            }
        }
    }

    #[test]
    fn a_hidden_pill_sends_nothing_and_wakes_nobody() {
        let rig = Rig::new();
        assert_eq!(rig.pass(&Feedback::new()), NOTHING);
    }

    #[test]
    fn the_pill_only_toggles_visibility_on_transitions() {
        let rig = Rig::new();
        let feedback = Feedback::new();
        for _ in 0..2 {
            feedback.publish(&PipelineEvent::Processing);
            rig.assert_visible(&feedback, true);
            rig.assert_visible(&feedback, false);
            feedback.publish(&PipelineEvent::Cancelled);
            rig.assert_hides_once(&feedback);
        }
    }

    #[test]
    fn a_recreated_window_reveals_even_if_the_old_one_never_painted_its_hide() {
        let rig = Rig::new();
        let feedback = Feedback::new();
        feedback.publish(&PipelineEvent::Processing);
        rig.assert_visible(&feedback, true);
        let mut root = rig.ctx.run_ui(Default::default(), |_| {});
        root.textures_delta.clear();
        assert!(!root
            .viewport_output
            .contains_key(&crate::overlay::viewport_id()));
        rig.assert_visible(&feedback, true);
    }

    // Windows also sends placement commands when the harness lacks a desktop.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_waveform_and_results_use_only_their_scheduled_ticks() {
        let rig = Rig::new();
        let feedback = Feedback::new();
        rig.pass_with_level(&feedback, Some(0.0));
        for level in [0.6, 0.2, 0.9] {
            let pass = rig.pass_with_level(&feedback, Some(level));
            assert_eq!(pass.own_wakes, [Duration::from_millis(33)]);
        }
        feedback.publish(&PipelineEvent::Processing);
        assert_eq!(rig.pass(&feedback).own_wakes, [Duration::from_millis(33)]);
        feedback.publish(&PipelineEvent::PastedLast);
        assert_eq!(rig.pass(&feedback).own_wakes, [Duration::from_millis(100)]);
    }

    /// A settings save restarts the pipeline, which swaps the feedback under
    /// a pill that is still on screen.
    #[test]
    fn a_pill_left_up_by_a_replaced_pipeline_still_hides() {
        let rig = Rig::new();
        let old = Feedback::new();
        old.publish(&PipelineEvent::Processing);
        rig.assert_visible(&old, true);
        old.disable();
        let new = Feedback::new();
        rig.assert_hides_once(&new);

        // The same with the new run already showing its own state.
        new.publish(&PipelineEvent::Processing);
        rig.assert_visible(&new, true);
        let newer = Feedback::new();
        newer.publish(&PipelineEvent::Processing);
        rig.assert_visible(&newer, false);
        newer.publish(&PipelineEvent::Cancelled);
        rig.assert_hides_once(&newer);
    }
}
