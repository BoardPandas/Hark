//! Where the main window opens, remembered across launches.
//!
//! eframe can do this itself, and for a single-window app it should. Hark is
//! not one: the recording pill is a second (deferred) viewport, and eframe's
//! auto-save runs at the end of *whichever* viewport just painted, storing that
//! viewport's geometry under the root window's key. Any dictation that outlived
//! the 30 s auto-save interval therefore saved the 160x40 pill as "the Hark
//! window", and the next launch restored a window barely bigger than its own
//! title bar — `min_inner_size` does not rescue it, because eframe clamps a
//! restored size only to a 64x64 floor. So `main.rs` turns eframe's window
//! persistence off and this module keeps the geometry, reading it from the root
//! viewport alone.
//!
//! Sizes and positions here are egui points, the same unit
//! `ViewportCommand::InnerSize` / `OuterPosition` and `ViewportInfo`'s rects
//! use, so a value round-trips exactly on an unchanged display.
//!
//! eframe still reads its own (possibly poisoned) key when it creates the
//! window, which is why [`Memory::tick`] applies our geometry on the first
//! pass rather than trusting what we were handed. The window starts hidden
//! (`main.rs`), so the correction lands before anything is on screen.

use eframe::Storage;

/// Our key in eframe's storage file. Deliberately not eframe's own `window`
/// key: that one stays whatever the last eframe wrote, and is ignored.
const KEY: &str = "hark_window_geometry";

/// Size the window opens at with nothing remembered.
pub const DEFAULT_SIZE: egui::Vec2 = egui::vec2(960.0, 640.0);
/// Smallest window the user can make. Doubles as the plausibility floor for a
/// captured geometry: anything under it is not a size a user chose — it is a
/// minimized window (Windows reports 0x0), or another viewport's.
pub const MIN_SIZE: egui::Vec2 = egui::vec2(720.0, 480.0);

/// A main-window placement: inner (client) size, and the outer top-left when
/// the platform reported one.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Geometry {
    size: egui::Vec2,
    pos: Option<egui::Pos2>,
}

/// The remembered geometry over one app run: restored at startup, refreshed
/// from the live window, written back by `App::save`.
pub struct Memory {
    /// Last plausible geometry the root viewport reported; what `save` writes.
    /// Seeded with the restored value so a run that never shows the window
    /// re-saves what it was given instead of forgetting it.
    last: Option<Geometry>,
    applied: bool,
}

impl Memory {
    /// Read the stored geometry (absent, unparsable, or implausible values all
    /// mean "no memory", which opens the default window).
    pub fn load(storage: Option<&dyn Storage>) -> Memory {
        Memory {
            last: storage
                .and_then(|s| s.get_string(KEY))
                .and_then(|text| parse(&text)),
            applied: false,
        }
    }

    /// Call once per `App::logic` pass — that is, from the root viewport only,
    /// the one viewport whose geometry is the main window's.
    pub fn tick(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if !self.applied {
            self.applied = true;
            apply(ctx, frame, self.last);
            // The command reaches the window after this pass, so the rect we
            // could read now is the one eframe created, not the one we want.
            return;
        }
        let Some(geometry) = capture(ctx) else {
            return;
        };
        // egui-winit only samples macOS zoom at creation. Check the standard
        // titled, resizable root outside egui's input lock: winit may mutate
        // styles to query zoom on borderless or fixed-size windows.
        #[cfg(target_os = "macos")]
        if frame.winit_window().is_some_and(|window| {
            window.is_minimized() == Some(true)
                || (window.is_decorated() && window.is_resizable() && window.is_maximized())
        }) {
            return;
        }
        self.last = Some(geometry);
    }

    pub fn save(&self, storage: &mut dyn Storage) {
        if let Some(g) = self.last {
            storage.set_string(KEY, format(g));
        }
    }
}

/// Keep the saved size even if we have to centre on an attached display.
/// A stale eframe key may have placed the root near the bottom of the screen.
fn apply(ctx: &egui::Context, frame: &eframe::Frame, remembered: Option<Geometry>) {
    let size = remembered.map_or(DEFAULT_SIZE, |g| g.size);
    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
    let Some(window) = frame.winit_window() else {
        return;
    };
    // Native Wayland leaves placement to the compositor.
    #[cfg(target_os = "linux")]
    if window.outer_position().is_err() {
        return;
    }

    let current = window.current_monitor();
    let zoom = ctx.zoom_factor();
    let monitors = window.available_monitors().map(|monitor| {
        let origin = monitor.position();
        let extent = monitor.size();
        let pixels = egui::Rect::from_min_size(
            egui::pos2(origin.x as f32, origin.y as f32),
            egui::vec2(extent.width as f32, extent.height as f32),
        );
        // OuterPosition uses the root window's scale. On macOS winit
        // expresses each monitor's desktop origin in its own backing scale,
        // so compare in AppKit points (adjusted for egui zoom) there.
        let scale = if cfg!(target_os = "macos") {
            monitor.scale_factor()
        } else {
            window.scale_factor()
        };
        (
            current.as_ref() == Some(&monitor),
            pixels / (zoom * scale as f32),
        )
    });
    if let Some(pos) = restore_position(remembered.and_then(|g| g.pos), size, monitors) {
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
    }
}

/// Test actual display rectangles: a gap between two monitors is off screen
/// too. Prefer the current monitor for the fallback only if still attached.
fn restore_position(
    saved: Option<egui::Pos2>,
    size: egui::Vec2,
    monitors: impl IntoIterator<Item = (bool, egui::Rect)>,
) -> Option<egui::Pos2> {
    let mut fallback = None;
    for (current, bounds) in monitors {
        if !bounds.is_finite() || bounds.width() <= 1.0 || bounds.height() <= 1.0 {
            continue;
        }
        // Allow the invisible resize border to extend just past the edge.
        if saved.is_some_and(|pos| bounds.contains(pos + egui::vec2(8.0, 8.0))) {
            return saved;
        }
        if current || fallback.is_none() {
            fallback = Some(bounds.min + ((bounds.size() - size) * 0.5).max(egui::Vec2::ZERO));
        }
    }
    fallback
}

/// Read the live root-viewport geometry, or `None` when it is not a placement
/// worth remembering (see [`MIN_SIZE`]).
fn capture(ctx: &egui::Context) -> Option<Geometry> {
    ctx.input(|i| {
        let v = i.viewport();
        if v.minimized == Some(true) || v.maximized == Some(true) || v.fullscreen == Some(true) {
            return None;
        }
        // On Wayland the client has a size but no desktop position, so
        // egui-winit supplies screen_rect alone. Its origin is window-local.
        // An occluded logic-only pass can still carry the previous UI input.
        let inner = v
            .inner_rect
            .or(i.raw.screen_rect.filter(|_| v.occluded != Some(true)))?;
        let size = normal_size(inner.size())?;
        let pos = v.outer_rect.map(|r| r.min).filter(|p| p.is_finite());
        Some(Geometry { size, pos })
    })
}

/// Round up the one-point allowance for whole-pixel rounding at fractional
/// scale. Accept the same values from earlier releases' storage.
fn normal_size(size: egui::Vec2) -> Option<egui::Vec2> {
    if !size.is_finite() || size.x + 1.0 < MIN_SIZE.x || size.y + 1.0 < MIN_SIZE.y {
        return None;
    }
    Some(size.max(MIN_SIZE))
}

/// `"width height"` plus `" x y"` when a position is known. Plain text on
/// purpose: no serde derive, and a hand-editable line if anyone ever has to
/// rescue a config by hand.
fn format(g: Geometry) -> String {
    match g.pos {
        Some(p) => format!("{} {} {} {}", g.size.x, g.size.y, p.x, p.y),
        None => format!("{} {}", g.size.x, g.size.y),
    }
}

fn parse(text: &str) -> Option<Geometry> {
    let parts: Vec<f32> = text
        .split_whitespace()
        .map(|n| n.parse::<f32>())
        .collect::<Result<_, _>>()
        .ok()?;
    let (size, pos) = match parts[..] {
        [w, h] => (egui::vec2(w, h), None),
        [w, h, x, y] => (egui::vec2(w, h), Some(egui::pos2(x, y))),
        _ => return None,
    };
    let size = normal_size(size)?;
    if pos.is_some_and(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return None;
    }
    Some(Geometry { size, pos })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Pos2, RawInput, Rect, ViewportId, ViewportInfo};

    fn capture_input(viewport: ViewportInfo, screen_rect: Option<Rect>) -> Option<Geometry> {
        let mut input = RawInput {
            screen_rect,
            ..Default::default()
        };
        input.viewports.insert(ViewportId::ROOT, viewport);
        let ctx = egui::Context::default();
        let mut geometry = None;
        let mut output = ctx.run_ui(input, |ui| geometry = capture(ui.ctx()));
        output.textures_delta.clear();
        geometry
    }

    #[test]
    fn wayland_remembers_the_resized_client_without_inventing_a_desktop_position() {
        let size = vec2(1140.0, 760.0);
        let rect = Rect::from_min_size(Pos2::ZERO, size);
        let g = capture_input(ViewportInfo::default(), Some(rect)).unwrap();
        assert_eq!(parse(&format(g)), Some(Geometry { size, pos: None }));
        assert_eq!(capture_input(ViewportInfo::default(), None), None);
        let occluded = ViewportInfo {
            occluded: Some(true),
            ..Default::default()
        };
        assert_eq!(capture_input(occluded, Some(rect)), None);
    }

    #[test]
    fn maximized_fullscreen_and_minimized_frames_do_not_replace_the_normal_geometry() {
        let ctx = egui::Context::default();
        let frame = eframe::Frame::_new_kittest();
        let mut memory = Memory::load(None);
        let mut input = RawInput::default();
        let tick = |memory: &mut Memory, input: &RawInput| {
            let _ = ctx.run_logic(input, |ctx| memory.tick(ctx, &frame));
        };
        tick(&mut memory, &input);
        let normal = Rect::from_min_size(pos2(45.0, 80.0), vec2(1010.0, 720.0));
        let viewport = input.viewports.entry(ViewportId::ROOT).or_default();
        viewport.inner_rect = Some(normal);
        viewport.outer_rect = Some(normal);
        tick(&mut memory, &input);
        let expected = memory.last.unwrap();
        for (minimized, maximized, fullscreen) in [
            (false, true, false),
            (false, false, true),
            (true, false, false),
        ] {
            let viewport = input.viewports.entry(ViewportId::ROOT).or_default();
            viewport.minimized = Some(minimized);
            viewport.maximized = Some(maximized);
            viewport.fullscreen = Some(fullscreen);
            viewport.inner_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0)));
            viewport.outer_rect = viewport.inner_rect;
            tick(&mut memory, &input);
            assert_eq!(memory.last, Some(expected));
        }
    }

    #[test]
    fn fractional_scale_rounding_preserves_the_minimum_and_position_across_launches() {
        // egui-winit scales the endpoints separately.
        let inner = Rect::from_min_size(pos2(769.0, 0.0), vec2(1080.0, 720.0)) / 1.5;
        assert!(inner.width() < MIN_SIZE.x);
        let viewport = ViewportInfo {
            inner_rect: Some(inner),
            outer_rect: Some(inner),
            ..Default::default()
        };
        let expected = Geometry {
            size: MIN_SIZE,
            pos: Some(inner.min),
        };
        let captured = capture_input(viewport, None).unwrap();
        assert_eq!(captured, expected);
        assert_eq!(parse(&format(captured)), Some(expected));
        let old = Geometry {
            size: inner.size(),
            ..expected
        };
        assert_eq!(parse(&format(old)), Some(expected));
        assert_eq!(parse("718 480 25 10"), None);
    }

    #[test]
    fn undocking_or_a_gap_between_displays_centres_on_an_attached_monitor() {
        let left = Rect::from_min_size(pos2(-1600.0, 200.0), vec2(1600.0, 900.0));
        let right = Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0));
        let both = [(false, right), (true, left)];
        let saved = Some(pos2(-1440.0, 250.0));
        assert_eq!(restore_position(saved, DEFAULT_SIZE, both), saved);
        assert_eq!(
            restore_position(saved, DEFAULT_SIZE, [(false, right)]),
            Some(pos2(480.0, 220.0))
        );
        assert_eq!(
            restore_position(Some(pos2(-1440.0, 50.0)), DEFAULT_SIZE, both),
            Some(pos2(-1280.0, 330.0))
        );
        assert_eq!(restore_position(saved, DEFAULT_SIZE, []), None);
    }

    #[test]
    fn geometry_round_trips_through_storage_text() {
        let g = Geometry {
            size: egui::vec2(1280.0, 800.0),
            pos: Some(egui::pos2(120.0, 64.0)),
        };
        assert_eq!(parse(&format(g)), Some(g));

        let sizeless = Geometry {
            size: egui::vec2(1024.0, 768.0),
            pos: None,
        };
        assert_eq!(parse(&format(sizeless)), Some(sizeless));
    }

    #[test]
    fn a_pill_sized_geometry_is_never_restored() {
        // The exact shape of the bug this module exists for: the 160x40
        // recording overlay saved as the main window.
        assert_eq!(parse("160 40 880 1000"), None);
        assert_eq!(parse("160 40"), None);
    }

    #[test]
    fn junk_is_no_memory_rather_than_a_bad_window() {
        for text in [
            "",
            "   ",
            "wide tall",
            "960",
            "960 640 10",
            "960 640 10 20 30",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
        assert_eq!(parse("960 inf 0 0"), None);
        assert_eq!(parse("960 640 NaN 0"), None);
    }

    #[test]
    fn the_minimum_window_size_is_still_worth_remembering() {
        let g = Geometry {
            size: MIN_SIZE,
            pos: Some(egui::pos2(0.0, 0.0)),
        };
        assert_eq!(parse(&format(g)), Some(g));
    }
}
