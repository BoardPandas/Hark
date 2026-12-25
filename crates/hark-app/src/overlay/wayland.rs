//! Wayland toplevels cannot be hidden by winit. Keep the pill passive while
//! mapped and let the parent withdraw it as soon as feedback ends. On either
//! Linux backend, retire the pill if it ever gets keyboard focus.

use super::viewport_id;
use eframe::wgpu::rwh::{HasDisplayHandle, RawDisplayHandle};
use egui::{Context, ViewportId};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Passive,
    Suppressed,
}

/// Use the actual backend, since X11 clients can run in a Wayland session
/// and wayland-client consumes WAYLAND_SOCKET when connecting.
pub(crate) fn init_display(cc: &eframe::CreationContext<'_>) {
    match cc.display_handle() {
        Ok(display) if matches!(display.as_raw(), RawDisplayHandle::Wayland(_)) => {
            cc.egui_ctx
                .data_mut(|data| data.insert_temp(viewport_id().0, Status::Passive));
        }
        Ok(_) => {}
        Err(err) => log::warn!("Could not identify the overlay display ({err})"),
    }
}

pub(super) fn status(ctx: &Context) -> Option<Status> {
    ctx.data(|data| data.get_temp(viewport_id().0))
}

/// An empty input region protects pointer clicks. If the compositor ever
/// targets the pill with keyboard focus, fall back to the tray and footer
/// for this app session. Keep this guard even for X11 override-redirect.
pub(super) fn reject_focus(ctx: &Context) -> bool {
    let status = status(ctx);
    if status == Some(Status::Suppressed) {
        return true;
    }
    if !ctx.input(|i| i.viewport().focused == Some(true)) {
        return false;
    }
    ctx.data_mut(|data| data.insert_temp(viewport_id().0, Status::Suppressed));
    log::warn!("Recording overlay received keyboard focus, disabling it for this session");
    // Ask to give up focus even if the compositor delays the next full root
    // pass. Wayland cannot unminimize, so only do this for a retired pill.
    ctx.send_viewport_cmd(if status == Some(Status::Passive) {
        egui::ViewportCommand::Minimized(true)
    } else {
        egui::ViewportCommand::Visible(false)
    });
    ctx.request_repaint_of(ViewportId::ROOT);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::{register, Feedback};
    use egui::{pos2, vec2, Rect, ViewportCommand, ViewportOutput};
    use hark_pipeline::{LevelMeter, PipelineEvent};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    fn root(ctx: &Context, feedback: &Arc<Feedback>) -> Option<ViewportOutput> {
        let mut output = ctx.run_ui(Default::default(), |ui| {
            register(
                ui.ctx(),
                LevelMeter::new(),
                Arc::new(AtomicBool::new(false)),
                feedback.clone(),
                Some(Rect::from_min_size(
                    pos2(1920.0, -200.0),
                    vec2(1920.0, 1200.0),
                )),
            );
        });
        output.textures_delta.clear();
        output.viewport_output.remove(&viewport_id())
    }

    #[test]
    fn x11_places_an_unmanaged_notification_before_reveal_in_the_childs_scale() {
        for (scale, target) in [(1.0, pos2(2784.0, 846.0)), (2.0, pos2(1344.0, 400.0))] {
            let ctx = Context::default();
            ctx.set_embed_viewports(false);
            let feedback = Arc::new(Feedback::new());
            feedback.publish(&PipelineEvent::Processing);
            let pill = root(&ctx, &feedback).unwrap();
            assert_eq!(pill.builder.active, Some(false));
            assert_eq!(pill.builder.override_redirect, Some(true));
            assert_eq!(
                pill.builder.window_type,
                Some(egui::X11WindowType::Notification)
            );
            assert_eq!(pill.builder.mouse_passthrough, Some(true));
            let callback = pill.viewport_ui_cb.as_ref().unwrap();
            let id = viewport_id();
            let pass = |origin, focused| {
                let mut input = egui::RawInput {
                    viewport_id: id,
                    ..Default::default()
                };
                let v = input.viewports.entry(id).or_default();
                v.native_pixels_per_point = Some(scale);
                v.focused = Some(focused);
                v.outer_rect = Some(Rect::from_min_size(origin, crate::overlay::WINDOW));
                let mut output = ctx.run_ui(input, |ui| callback(ui));
                output.textures_delta.clear();
                let mut commands = output.viewport_output.remove(&id).unwrap().commands;
                // egui also initializes the native theme on a new viewport.
                commands.retain(|cmd| !matches!(cmd, ViewportCommand::SetTheme(_)));
                commands
            };
            assert_eq!(
                pass(pos2(0.0, 0.0), false),
                [
                    ViewportCommand::OuterPosition(target),
                    ViewportCommand::Visible(true)
                ]
            );
            assert!(pass(target, false).is_empty());
            assert_eq!(pass(target, true), [ViewportCommand::Visible(false)]);
            assert!(root(&ctx, &feedback).is_none());
        }
    }

    /// Did the child ask the root to withdraw it now?
    fn child(ctx: &Context, pill: &ViewportOutput, focused: bool) -> bool {
        let wake = Arc::new(AtomicBool::new(false));
        let seen = wake.clone();
        ctx.set_repaint_observer(move |info| {
            if info.viewport_id == ViewportId::ROOT && info.delay.is_zero() {
                seen.store(true, Ordering::Relaxed);
            }
        });
        let callback = pill.viewport_ui_cb.as_ref().unwrap();
        let id = viewport_id();
        let mut input = egui::RawInput {
            viewport_id: id,
            ..Default::default()
        };
        input.viewports.entry(id).or_default().focused = Some(focused);
        let mut output = ctx.run_ui(input, |ui| callback(ui));
        output.textures_delta.clear();
        let commands = &output.viewport_output[&id].commands;
        assert_eq!(
            commands.contains(&ViewportCommand::Minimized(true)),
            focused
        );
        assert!(!commands.iter().any(|cmd| matches!(
            cmd,
            ViewportCommand::Visible(_) | ViewportCommand::OuterPosition(_)
        )));
        wake.load(Ordering::Relaxed)
    }

    #[test]
    fn wayland_withdraws_the_passive_surface_while_x11_keeps_its_hidden_window() {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        let feedback = Arc::new(Feedback::new());
        let x11 = root(&ctx, &feedback).unwrap().builder;
        assert_eq!(x11.visible, Some(false));
        assert_eq!(x11.mouse_passthrough, Some(true));
        // Position is sent by the child before reveal, once its scale is known.
        assert_eq!(x11.position, None);

        ctx.data_mut(|data| data.insert_temp(viewport_id().0, Status::Passive));
        assert!(root(&ctx, &feedback).is_none());
        for _ in 0..2 {
            feedback.publish(&PipelineEvent::Processing);
            let pill = root(&ctx, &feedback).unwrap();
            assert_eq!(pill.builder.active, Some(false));
            assert_eq!(pill.builder.mouse_passthrough, Some(true));
            assert_eq!(pill.builder.override_redirect, None);
            assert_eq!(pill.builder.window_type, None);
            assert_eq!(pill.builder.position, None);
            assert!(!child(&ctx, &pill, false));
            feedback.publish(&PipelineEvent::Cancelled);
            assert!(child(&ctx, &pill, false));
            assert!(!child(&ctx, &pill, false));
            assert!(root(&ctx, &feedback).is_none());
        }
        // Feedback can end before the surface ever gets a paint.
        feedback.publish(&PipelineEvent::Processing);
        let pill = root(&ctx, &feedback).unwrap();
        feedback.publish(&PipelineEvent::Cancelled);
        assert!(child(&ctx, &pill, false));
        assert!(root(&ctx, &feedback).is_none());
    }

    #[test]
    fn a_compositor_that_focuses_the_pill_cannot_reopen_it_on_the_next_dictation() {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        ctx.data_mut(|data| data.insert_temp(viewport_id().0, Status::Passive));
        let feedback = Arc::new(Feedback::new());
        feedback.publish(&PipelineEvent::Processing);
        let pill = root(&ctx, &feedback).unwrap();
        assert!(child(&ctx, &pill, true));
        assert!(root(&ctx, &feedback).is_none());
        feedback.publish(&PipelineEvent::Cancelled);
        assert!(root(&ctx, &feedback).is_none());
        feedback.publish(&PipelineEvent::Processing);
        assert!(root(&ctx, &feedback).is_none());
    }
}
