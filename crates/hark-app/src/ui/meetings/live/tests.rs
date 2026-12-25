use super::*;
use egui::{pos2, vec2, Context, Event, Pos2, RawInput, Rect, Shape};

fn line(i: u64) -> LiveSegment {
    // One to five wrapped rows, so heights differ.
    LiveSegment {
        channel: (i % 2) as u8,
        speaker: None,
        start_ms: i * 4_000,
        end_ms: i * 4_000 + 1_000,
        text: format!("line {i} {}", "and some more words ".repeat(i as usize % 9)),
    }
}

fn lines(n: u64) -> Vec<LiveSegment> {
    (0..n).map(line).collect()
}

/// A pane in a window, and what its last frame did.
struct Rig {
    ctx: Context,
    pane: LivePane,
    size: egui::Vec2,
    /// Draw every line, as the pane did before it skipped any.
    lay_out_all: bool,
    time: f64,
}

#[derive(Debug, PartialEq)]
struct Frame {
    /// Text on screen and where.
    text: Vec<(String, Pos2)>,
    /// Bounds of everything painted, scroll bar included.
    painted: Vec<Rect>,
    copied: Vec<String>,
}

impl Rig {
    fn new(lay_out_all: bool) -> Self {
        let ctx = Context::default();
        theme::apply(&ctx);
        Rig {
            ctx,
            pane: LivePane::default(),
            size: vec2(500.0, 400.0),
            lay_out_all,
            time: 0.0,
        }
    }

    fn frame(&mut self, lines: &[LiveSegment], events: Vec<Event>) -> Frame {
        self.time += 1.0 / 60.0;
        if self.lay_out_all {
            self.pane.rows.clear();
        }
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let pane = &mut self.pane;
        let mut out = self.ctx.run_ui(input, |ui| pane.show(ui, Some("m"), lines));
        out.textures_delta.clear();
        let on_screen = |c: &&egui::epaint::ClippedShape| {
            c.clip_rect.intersects(c.shape.visual_bounding_rect())
        };
        let shapes: Vec<_> = out.shapes.iter().filter(on_screen).collect();
        Frame {
            text: shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos)),
                    _ => None,
                })
                .collect(),
            painted: shapes
                .iter()
                .map(|c| c.shape.visual_bounding_rect())
                .collect(),
            copied: out
                .platform_output
                .commands
                .into_iter()
                .filter_map(|c| match c {
                    egui::OutputCommand::CopyText(t) => Some(t),
                    _ => None,
                })
                .collect(),
        }
    }

    fn settle(&mut self, lines: &[LiveSegment]) -> Frame {
        for _ in 0..40 {
            self.frame(lines, Vec::new());
        }
        self.frame(lines, Vec::new())
    }

    /// Lines laid out by one more idle frame: each allocates its three labels.
    fn laid_out(&mut self, lines: &[LiveSegment]) -> usize {
        let sizes = self.pane.rows.sizes_mut();
        // Poison the sizes: a drawn line overwrites its own.
        let before = sizes.clone();
        sizes.iter_mut().flatten().for_each(|s| s.x += 0.25);
        let poisoned = sizes.clone();
        self.frame(lines, Vec::new());
        let sizes = self.pane.rows.sizes_mut();
        let drawn = sizes.iter().zip(&poisoned).filter(|(a, b)| a != b).count();
        *sizes = before;
        drawn
    }
}

fn wheel(y: f32) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos2(200.0, 100.0)),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        },
    ]
}

fn has_line(frame: &Frame, i: u64) -> bool {
    let start = format!("line {i} ");
    frame.text.iter().any(|(t, _)| t.starts_with(&start))
}

/// Drive the skipping pane and a pane that lays out every line through the
/// same steps; every frame must look the same.
fn assert_same(steps: impl Fn(&mut Rig) -> Vec<Frame>) -> Vec<Frame> {
    let (all, skipping) = (steps(&mut Rig::new(true)), steps(&mut Rig::new(false)));
    for (i, (a, b)) in all.iter().zip(&skipping).enumerate() {
        assert_eq!(a, b, "step {i}");
    }
    skipping
}

#[test]
fn only_visible_lines_are_laid_out_however_long_the_meeting() {
    let count = |n| {
        let lines = lines(n);
        let mut rig = Rig::new(false);
        rig.settle(&lines);
        rig.laid_out(&lines)
    };
    let (short, long) = (count(100), count(2_500));
    assert!(short > 0 && short < 15, "{short}");
    assert!(long > 0 && long < 15, "{long}");
    // The count does see a pane that draws everything.
    let lines = lines(100);
    let mut all = Rig::new(true);
    all.settle(&lines);
    assert_eq!(all.laid_out(&lines), 100);
}

#[test]
fn it_follows_new_lines_at_the_bottom_and_stays_put_when_scrolled_up() {
    let frames = assert_same(|rig| {
        let mut all = lines(200);
        let mut frames = vec![rig.settle(&all)];
        all.push(line(200));
        frames.push(rig.frame(&all, Vec::new()));
        frames.push(rig.settle(&all));
        for _ in 0..30 {
            frames.push(rig.frame(&all, wheel(90.0)));
        }
        frames.push(rig.settle(&all));
        for i in 201..210 {
            all.push(line(i));
            frames.push(rig.frame(&all, Vec::new()));
        }
        frames.push(rig.settle(&all));
        for _ in 0..60 {
            frames.push(rig.frame(&all, wheel(-900.0)));
        }
        frames.push(rig.settle(&all));
        frames
    });
    assert!(has_line(&frames[0], 199), "opens at the bottom");
    assert!(has_line(&frames[2], 200), "follows a new line");
    let (up, later) = (&frames[33], &frames[43]);
    assert!(!has_line(up, 200), "scrolled away from the bottom");
    assert_eq!(up.text, later.text, "new lines do not move what is read");
    assert!(has_line(frames.last().unwrap(), 209), "back at the bottom");
}

#[test]
fn a_late_line_in_the_middle_and_a_new_meeting_keep_every_size_right() {
    assert_same(|rig| {
        let mut all = lines(120);
        let late = all.remove(60);
        let mut frames = vec![rig.settle(&all)];
        all.insert(60, late);
        frames.push(rig.settle(&all));
        // Same number of lines, other text: a different meeting.
        rig.pane.meeting = Some("earlier".into());
        let other: Vec<_> = (0..120).map(|i| line(i + 4)).collect();
        frames.push(rig.settle(&other));
        frames
    });
    // One new line measures one line, not the whole meeting.
    let mut rig = Rig::new(false);
    let mut all = lines(120);
    let late = all.remove(60);
    rig.settle(&all);
    all.insert(60, late);
    rig.pane.sync(Some("m"), &all);
    let unknown: Vec<usize> = (0..120)
        .filter(|i| rig.pane.rows.sizes_mut()[*i].is_none())
        .collect();
    assert_eq!(unknown, [60]);
}

#[test]
fn resizing_lettering_and_scale_measure_the_lines_again() {
    let frames = assert_same(|rig| {
        let all = lines(150);
        let mut frames = vec![rig.settle(&all)];
        for _ in 0..10 {
            rig.frame(&all, wheel(200.0));
        }
        rig.size.x = 320.0;
        frames.push(rig.settle(&all));
        theme::set_lettering(&rig.ctx, theme::Lettering::Wizard);
        frames.push(rig.frame(&all, Vec::new()));
        frames.push(rig.settle(&all));
        rig.ctx.set_zoom_factor(1.3);
        frames.push(rig.settle(&all));
        theme::set_appearance(&rig.ctx, theme::Appearance::Dark);
        frames.push(rig.settle(&all));
        frames
    });
    assert_ne!(frames[0].painted, frames[1].painted, "narrower");
    assert_ne!(frames[1].painted, frames[3].painted, "other lettering");
    assert_ne!(frames[3].painted, frames[4].painted, "larger scale");
}

#[test]
fn text_dragged_over_several_lines_is_copied_the_same() {
    let press = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let frames = assert_same(|rig| {
        let all = lines(200);
        rig.settle(&all);
        let (from, to) = (pos2(150.0, 60.0), pos2(260.0, 190.0));
        rig.frame(&all, vec![Event::PointerMoved(from)]);
        rig.frame(&all, vec![press(from, true)]);
        rig.frame(&all, vec![Event::PointerMoved(to)]);
        rig.frame(&all, vec![press(to, false)]);
        rig.settle(&all);
        let copied = rig.frame(&all, vec![Event::Copy]);
        // A selection scrolled out of view ends, as it always has in egui.
        for _ in 0..20 {
            rig.frame(&all, wheel(200.0));
        }
        rig.settle(&all);
        let gone = rig.frame(&all, vec![Event::Copy]);
        vec![copied, gone]
    });
    assert_eq!(frames[0].copied.len(), 1);
    assert!(frames[0].copied[0].contains('\n'), "spans several lines");
    assert!(frames[1].copied.is_empty());
}

/// The one difference: lines out of view have no AccessKit node any more, as
/// in the finished transcript. Visible ones keep theirs, and Tab still has
/// nothing to stop at in the pane.
#[test]
fn screen_readers_get_the_visible_lines_and_tab_skips_the_pane() {
    let all = lines(200);
    let mut rig = Rig::new(false);
    rig.ctx.enable_accesskit();
    rig.settle(&all);
    let pane = &mut rig.pane;
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, rig.size)),
        events: vec![Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }],
        ..Default::default()
    };
    let mut out = rig.ctx.run_ui(input, |ui| pane.show(ui, Some("m"), &all));
    out.textures_delta.clear();
    let nodes = out.platform_output.accesskit_update.unwrap().nodes;
    let named = |i: u64| {
        let start = format!("line {i} ");
        nodes.iter().any(|(_, n)| {
            [n.label(), n.value()]
                .into_iter()
                .flatten()
                .any(|t| t.starts_with(&start))
        })
    };
    assert!(named(199));
    assert!(!named(0));
    assert_eq!(rig.ctx.memory(|m| m.focused()), None);
}
