//! Floating dictation feedback: a live waveform while recording, processing
//! and model-loading states, followed by brief insertion or error feedback.
//!
//! It is an egui **deferred viewport** (a second borderless OS window driven
//! by the same main-thread event loop), so it honours the one hard rule: no
//! UI off the main thread. It is registered from [`crate::app`]'s `logic`
//! (which runs even while Hark's main window is hidden in the tray, unlike
//! `ui`), so the overlay works during normal daemon operation.
//!
//! On Windows, macOS and X11, keep one window for the life of the pipeline.
//! Creating a window per dictation caused two problems:
//!
//! 1. *A crash.* A new viewport is a new OS window and a new `wgpu::Surface`,
//!    created and destroyed on **every dictation** — dozens an hour in real
//!    use. That churn is what eventually lost the GPU device, and it landed at
//!    teardown, so a dictation would paste its text and the app would then
//!    vanish. Nothing in eframe or egui-wgpu recovers from a lost device.
//! 2. *A visible flash.* A window created per dictation is necessarily created,
//!    placed, stripped and clipped **while already on screen** (`place`,
//!    `strip_frame_styles` and `shape_to_capsule` can only run once the window
//!    exists). Every activation therefore flashed a default-placed, fully
//!    framed, unclipped rectangle before it became a pill.
//!
//! One persistent window fixes both: it is created hidden, shaped once while
//! nobody can see it, and thereafter only moved and toggled. This works because
//! **eframe paints invisible windows** — `run.rs` calls `run_ui_and_paint` on
//! them directly, precisely so a queued `Visible(true)` is processed (egui
//! #5229) — so the callback still runs while hidden and can do its Win32 work
//! there. A window with no repaint scheduled simply sleeps, so an idle overlay
//! costs nothing.
//!
//! Native Wayland cannot hide or position a winit window. There we register
//! only while feedback is visible, with an empty input region even before
//! the parent gets its next chance to retire the viewport.
//!
//! **The parent cannot be relied on to be awake, so this window still takes
//! itself off screen.** While the pill animates the parent may not get a pass
//! for seconds: a visible window is painted only when the OS delivers a paint,
//! `WM_PAINT` is the lowest priority message Windows has, and an animating sibling
//! with a vsync-blocking buffer swap keeps the message queue from ever being
//! empty long enough. So `paint` reads the pipeline's recording flag directly
//! and reads the event pump's feedback snapshot directly. Its own pass expires
//! terminal feedback and hides the window without waiting for the parent.
//!
//! Placement is platform-split on purpose. egui only ever exposes a monitor
//! *size*, never its origin or its own DPI, which is not enough to position a
//! window on a multi-monitor desktop. X11 uses winit's monitor bounds, and
//! Windows asks Win32 for the real work area (`place`). Getting this
//! wrong does not look like a bug — the pill is created and painted as usual,
//! just at coordinates no monitor covers.
//!
//! Hark injects into the focused app. Request a nonactivating window and
//! disable the pill for this session if it gets keyboard focus on Linux.
//!
//! Only Linux sets `with_mouse_passthrough`. On Windows winit
//! implements passthrough by adding `WS_EX_LAYERED` to the window, and a
//! layered window is composited by DWM from a redirection bitmap that our
//! hardware surface never fills with per-pixel alpha — so the transparent area
//! renders as an opaque white (or black) box around the pill instead of showing
//! the desktop (egui #2537). That is a DWM/Win32 property, not a renderer one,
//! so it holds whichever backend eframe picked. The pill is visible during
//! dictation and brief result feedback, and never activates; the small bottom-centre rect
//! briefly swallowing a click matters far less than a broken-looking box.
//!
//! A Win32 window region (`shape_to_capsule`) works with either eframe
//! backend. Verify on real hardware before replacing it with per-pixel alpha.
//!
//! Even with `with_decorations(false)`, winit leaves caption styles on
//! the window. A region makes Windows draw them over the pill, so
//! `strip_frame_styles` removes them before we apply the region.

use crate::theme;
use hark_pipeline::LevelMeter;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
mod feedback;
mod paint;
#[cfg(target_os = "linux")]
mod wayland;
pub use feedback::Feedback;
#[cfg(windows)]
pub(crate) use paint::{find_window, raise};
#[cfg(target_os = "linux")]
pub(crate) use wayland::init_display;

const TITLE: &str = "Hark recording";
// Window lookup runs every frame. Encode the title only once.
#[cfg(windows)]
static WIN_TITLE: std::sync::LazyLock<windows::core::HSTRING> =
    std::sync::LazyLock::new(|| TITLE.into());

/// Logical size of the overlay window. The window *is* the capsule: it is
/// filled edge to edge with the pill and, on Windows, clipped to that rounded
/// shape by the OS (`shape_to_capsule`). Relying on per-pixel window
/// transparency instead renders an opaque box around the pill rather than the
/// desktop, so we do not rely on it and cut the window to the pill's outline
/// instead.
const WINDOW: egui::Vec2 = theme::OVERLAY_SIZE;
/// Fraction of the screen height to float above the bottom edge.
#[cfg(not(target_os = "macos"))]
const BOTTOM_MARGIN_FRAC: f32 = 0.09;

/// The event pump and the parent must always address the same viewport.
pub fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("hark_recording_overlay")
}

/// X11 positions the pill on the root window's monitor. Pass physical
/// desktop bounds to the child, which may still be using a different scale.
pub fn root_monitor(frame: &eframe::Frame) -> Option<egui::Rect> {
    if cfg!(any(windows, target_os = "macos")) {
        return None;
    }
    let monitor = frame.winit_window()?.current_monitor()?;
    let origin = monitor.position();
    let extent = monitor.size();
    Some(egui::Rect::from_min_size(
        egui::pos2(origin.x as f32, origin.y as f32),
        egui::vec2(extent.width as f32, extent.height as f32),
    ))
    .filter(|rect| rect.width() > 1.0 && rect.height() > 1.0)
}

/// Called on every parent pass while the pipeline is live. Skipping registration
/// retires the deferred viewport at the end of the parent pass.
///
/// `recording` is the pipeline's live capture flag, which `paint` uses both to
/// reveal the pill and to take it off screen without waiting for a parent pass
/// (see the module docs).
///
/// `monitor` is the X11 desktop rectangle in pixels when known.
pub fn register(
    ctx: &egui::Context,
    meter: Arc<LevelMeter>,
    recording: Arc<AtomicBool>,
    feedback: Arc<Feedback>,
    monitor: Option<egui::Rect>,
) {
    let id = viewport_id();
    #[cfg(target_os = "linux")]
    let wayland = match wayland::status(ctx) {
        None => false,
        Some(wayland::Status::Suppressed) => return,
        Some(wayland::Status::Passive) => {
            if feedback.state(recording.load(std::sync::atomic::Ordering::Relaxed))
                == feedback::State::Hidden
            {
                return;
            }
            true
        }
    };
    #[cfg(not(target_os = "linux"))]
    let wayland = false;
    #[cfg(target_os = "macos")]
    {
        let visible = feedback.state(recording.load(std::sync::atomic::Ordering::Relaxed))
            != feedback::State::Hidden;
        crate::macos::place_overlay(TITLE, false);
        if !crate::macos::overlay_visible(TITLE, visible) && visible {
            // Deferred native window creation completes after this parent pass.
            ctx.request_repaint_after_for(
                std::time::Duration::from_millis(50),
                egui::ViewportId::ROOT,
            );
        }
        if visible {
            ctx.request_repaint_of(id);
        }
    }

    let builder = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size(WINDOW)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_always_on_top()
        .with_taskbar(false)
        // Persistent windows start hidden for placement and shaping. Keep the
        // builder constant so its diff never fights paint's visibility commands.
        .with_visible(wayland)
        // Never take focus: injection targets the previously focused app.
        .with_active(false);

    #[cfg(target_os = "linux")]
    let builder = builder.with_mouse_passthrough(true);
    // X11 ignores with_active(false). Bypass window-manager activation at
    // map time. The hidden child places itself before its first reveal,
    // once its actual pixels-per-point is known.
    #[cfg(target_os = "linux")]
    let builder = if wayland {
        builder
    } else {
        builder
            .with_window_type(egui::X11WindowType::Notification)
            .with_override_redirect(true)
    };

    ctx.show_viewport_deferred(id, builder, move |ui, _class| {
        paint::paint(ui, &meter, &recording, &feedback, monitor, wayland);
    });
}

/// Clamp offsets within the monitor before adding its (possibly negative)
/// virtual desktop origin.
#[cfg(not(any(windows, target_os = "macos")))]
fn bottom_centre(monitor: egui::Rect) -> egui::Pos2 {
    let x = (monitor.width() - WINDOW.x) / 2.0;
    let y = monitor.height() - WINDOW.y - monitor.height() * BOTTOM_MARGIN_FRAC;
    monitor.min + egui::vec2(x.max(0.0), y.max(0.0))
}

/// Place the pill for the dictation that is starting.
///
/// This has to happen per dictation rather than at creation: the window now
/// outlives individual dictations, and between two of them the user may have
/// moved to another monitor. All platforms compare against where the window
/// actually is and send nothing when it is already there, because this runs on
/// every frame of a hold and a redundant move is a window-manager round trip
/// per frame.
#[cfg(not(any(windows, target_os = "macos")))]
fn place(ctx: &egui::Context, monitor: Option<egui::Rect>) {
    let Some(monitor) = monitor else {
        return;
    };
    let target = bottom_centre(monitor / ctx.pixels_per_point());
    let placed = ctx
        .input(|i| i.viewport().outer_rect)
        .is_some_and(|r| (r.min.x - target.x).abs() <= 2.0 && (r.min.y - target.y).abs() <= 2.0);
    if !placed {
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(target));
    }
}

/// Put the pill on the bottom-centre of the monitor the user is working on.
///
/// `ViewportBuilder::with_position` cannot do this. egui hands it to winit as a
/// *logical* position in virtual-desktop coordinates (origin = top-left of the
/// primary monitor), converted with the scale factor winit guesses before the
/// window belongs to any monitor — while the only geometry egui exposes,
/// `monitor_size`, is a size with no origin. Computing a position from that
/// size alone silently assumes the current monitor starts at (0, 0) and shares
/// the primary's DPI. On a multi-monitor, mixed-scaling desktop both are false,
/// and the pill lands on the wrong monitor or in the dead space between them:
/// created, painted, and never visible. (egui's own
/// `ViewportCommand::center_on_screen` makes the same assumption.)
///
/// So ask Win32 for the work area in real desktop pixels and move the window
/// there. `ViewportCommand::OuterPosition` is applied as
/// `pixels_per_point * pos`, so dividing by this window's own
/// `pixels_per_point` round-trips to the exact physical pixel no matter which
/// monitor the window currently sits on.
#[cfg(windows)]
fn place(ctx: &egui::Context, _monitor: Option<egui::Rect>) {
    let Some(target) = work_area_position(ctx.zoom_factor()) else {
        // No usable monitor geometry: leave the window where the OS put it.
        // Visible in the wrong place beats moved to a computed nowhere.
        return;
    };
    let ppp = ctx.pixels_per_point();
    // `outer_rect` is the ground truth for "am I already there", and is in
    // points of this window's own scale factor, so compare in physical pixels.
    // Checking the window itself also places a replacement window after
    // a pipeline restart, even when the target has not changed.
    let placed = ctx.input(|i| i.viewport().outer_rect).is_some_and(|r| {
        (r.min.x * ppp - target.x).abs() <= 2.0 && (r.min.y * ppp - target.y).abs() <= 2.0
    });
    if placed {
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
        target.x / ppp,
        target.y / ppp,
    )));
}

/// The pill's top-left in physical desktop pixels, from the work area (taskbar
/// excluded) of the monitor holding the foreground window. The overlay never
/// takes focus, so that window is still the app being dictated into — the
/// monitor the user is looking at. `None` if Windows will not tell us.
#[cfg(windows)]
fn work_area_position(zoom: f32) -> Option<egui::Pos2> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    // SAFETY: Win32 supplies the foreground handle. With no foreground
    // window, the origin is on the primary monitor.
    let monitor = unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_invalid() {
            // A bare desktop with nothing focused: the primary monitor is the
            // only defensible guess.
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromWindow(foreground, MONITOR_DEFAULTTOPRIMARY)
        }
    };

    let (work, dpi_x) = work_area(monitor).ok()?;
    let scale = zoom * dpi_x as f32 / 96.0;

    let (window_w, window_h) = (WINDOW.x * scale, WINDOW.y * scale);
    let work_w = (work.right - work.left) as f32;
    let work_h = (work.bottom - work.top) as f32;
    Some(egui::pos2(
        work.left as f32 + (work_w - window_w) / 2.0,
        work.bottom as f32 - window_h - work_h * BOTTOM_MARGIN_FRAC,
    ))
}

/// Work area in desktop pixels and effective DPI for the selected monitor.
#[cfg(windows)]
pub(crate) fn work_area(
    monitor: windows::Win32::Graphics::Gdi::HMONITOR,
) -> Result<(windows::Win32::Foundation::RECT, u32), &'static str> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

    // Set cbSize before querying. A rejected handle leaves rcWork all zeros.
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: both Win32 getters take a monitor from MonitorFromPoint or
    // MonitorFromWindow and write to initialized local out-parameters.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err("no monitor information");
    }
    // Mixed scaling requires this monitor's DPI to convert points to pixels.
    let (mut dpi_x, mut dpi_y) = (96_u32, 96_u32);
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }
        .map_err(|_| "no monitor DPI")?;
    Ok((info.rcWork, dpi_x))
}

/// Turn the overlay's OS window into a real borderless capsule: strip the frame
/// styles winit leaves on it, then clip the window to the pill's outline.
///
/// The window is drawn edge to edge as an opaque capsule; the region cuts the
/// actual window to that shape so the corners outside it are not part of the
/// window at all. That sidesteps window transparency entirely — which is broken
/// here (see [`WINDOW`]) — so no opaque margin can show, and clicks outside the
/// pill fall through to the app underneath instead of being swallowed.
///
/// The region is idempotent per window: we cache the last handle+size we
/// clipped, so it runs once when the window is created and again only if its
/// size or DPI changes, not every frame. `strip_frame_styles` reports whether
/// it just restyled the window, which is exactly the "this handle is a window we
/// have not shaped yet" signal — needed because Windows recycles HWND values, so
/// a window rebuilt after a pipeline restart could otherwise match the cached
/// key and never get its region.
#[cfg(windows)]
fn shape_to_capsule() {
    use std::cell::Cell;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

    thread_local! {
        // (HWND as isize, width_px, height_px) of the last window we clipped.
        static LAST: Cell<(isize, i32, i32)> = const { Cell::new((0, 0, 0)) };
    }

    // One pill in a single Hark instance makes the title unique. With two,
    // lookup could find a stale, already shaped window and leave the live
    // pill an unclipped rectangle.
    let Some(hwnd) = find_window(&WIN_TITLE) else {
        return;
    };
    // Before the region: a framed window that then gets a region is precisely
    // the combination that makes Windows draw the caption buttons by hand.
    let restyled = strip_frame_styles(hwnd);

    // SAFETY: the lookup validated the handle and the RECT is initialized.
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc) }.is_err() {
        return;
    }
    let (wpx, hpx) = (rc.right - rc.left, rc.bottom - rc.top);
    if wpx <= 0 || hpx <= 0 {
        return;
    }

    let key = (hwnd.0 as isize, wpx, hpx);
    if !restyled && LAST.with(|last| last.get()) == key {
        return;
    }

    // Inset the region 1px so its hard (unantialiased) edge lands on solid pill
    // pixels, clipping off the soft edge that would otherwise composite to a
    // bright fringe where window transparency does not work. A full-height
    // corner ellipse makes the ends semicircular — a capsule.
    let region = unsafe { CreateRoundRectRgn(1, 1, wpx - 1, hpx - 1, hpx, hpx) };
    if region.0.is_null() {
        return;
    }
    // SetWindowRgn takes ownership of the region on success; do not free it.
    if unsafe { SetWindowRgn(hwnd, Some(region), true) } != 0 {
        LAST.with(|last| last.set(key));
    }
}

/// Remove the caption/border/system-menu styles winit leaves on an
/// "undecorated" window, making the overlay a plain `WS_POPUP`. Returns whether
/// anything actually changed — true exactly once per freshly created window.
///
/// winit does not undecorate by style: it keeps `WS_CAPTION | WS_BORDER |
/// WS_SYSMENU` (plus the min/max boxes) on every window and hides the frame in
/// its `WM_NCCALCSIZE` handler, which forwards to `DefWindowProc` whenever
/// `wParam` is `FALSE`. Left in place, those styles are what let Windows paint
/// minimise/maximise/close buttons across the top of the pill once the window
/// has a region, and what make the pill a window the user can close on its own —
/// neither of which a transient recording cue should ever be.
///
/// `SWP_NOACTIVATE` is load-bearing: injection targets the previously focused
/// app, so nothing here may hand the overlay focus.
#[cfg(windows)]
pub(crate) fn strip_frame_styles(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
        WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME,
        WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    };

    let framed = (WS_CAPTION.0
        | WS_BORDER.0
        | WS_DLGFRAME.0
        | WS_SYSMENU.0
        | WS_THICKFRAME.0
        | WS_MINIMIZEBOX.0
        | WS_MAXIMIZEBOX.0) as isize;
    let framed_ex = (WS_EX_WINDOWEDGE.0 | WS_EX_CLIENTEDGE.0 | WS_EX_DLGMODALFRAME.0) as isize;

    // SAFETY: plain Win32 style getters/setters on a handle already validated by
    // the caller. Neither call has an out-param.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    let want = (style & !framed) | WS_POPUP.0 as isize;
    let want_ex = ex_style & !framed_ex;
    if style == want && ex_style == want_ex {
        return false;
    }

    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, want);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want_ex);
        // A style change is only honoured once the frame is recalculated, and
        // SetWindowPos is the documented way to ask for that.
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED
                | SWP_NOMOVE
                | SWP_NOSIZE
                | SWP_NOZORDER
                | SWP_NOOWNERZORDER
                | SWP_NOACTIVATE,
        );
    }
    true
}

#[cfg(target_os = "macos")]
fn place(_ctx: &egui::Context, _monitor: Option<egui::Rect>) {
    crate::macos::place_overlay(TITLE, false);
}
