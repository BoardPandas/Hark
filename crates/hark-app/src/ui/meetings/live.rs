//! The live transcript of the meeting being recorded: a short pane that
//! follows new lines unless the user scrolled up.

use super::rows::MeasuredRows;
use crate::theme;
use egui::{RichText, ScrollArea, Ui};
use hark_pipeline::meeting::LiveSegment;

/// Tells one line from another. Lines are only ever inserted, never edited.
type LineKey = (u64, u8, usize);

fn line_key(line: &LiveSegment) -> LineKey {
    (line.start_ms, line.channel, line.text.len())
}

#[derive(Default)]
pub(super) struct LivePane {
    meeting: Option<String>,
    lines: Vec<LineKey>,
    rows: MeasuredRows,
}

impl LivePane {
    pub fn show(&mut self, ui: &mut Ui, meeting: Option<&str>, lines: &[LiveSegment]) {
        ui.add_space(theme::GAP);
        if lines.is_empty() {
            ui.label(
                RichText::new("Lines appear here about half a minute after they are said.")
                    .small()
                    .weak(),
            );
            return;
        }
        self.sync(meeting, lines);
        ScrollArea::vertical()
            .id_salt("meeting-live")
            .max_height(220.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                self.rows.begin(ui, lines.len());
                for (i, line) in lines.iter().enumerate() {
                    // No estimate: the pane opens at the bottom, so a wrong
                    // guess above would move the lines while scrolling up.
                    if !self.rows.skip(ui, i, None) {
                        let size = draw(ui, line);
                        self.rows.measured(i, size);
                    }
                }
            });
    }

    /// Carry measured sizes over to the lines as they are now. Chunks land out
    /// of order, so a new line is not always the last one.
    fn sync(&mut self, meeting: Option<&str>, lines: &[LiveSegment]) {
        if self.meeting.as_deref() != meeting {
            self.meeting = meeting.map(str::to_owned);
            self.lines.clear();
            self.rows.clear();
        }
        if self.lines.len() == lines.len() {
            return;
        }
        let mut old = self.lines.iter().enumerate().peekable();
        self.rows.remap(lines.iter().map(|line| {
            old.next_if(|(_, key)| **key == line_key(line))
                .map(|(i, _)| i)
        }));
        self.lines = lines.iter().map(line_key).collect();
    }
}

fn draw(ui: &mut Ui, line: &LiveSegment) -> egui::Vec2 {
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(hark_meeting::export::format_timestamp(line.start_ms))
                .small()
                .weak(),
        );
        ui.label(RichText::new(if line.channel == 0 { "Me" } else { "Them" }).strong());
        ui.label(&line.text);
    })
    .response
    .rect
    .size()
}

#[cfg(test)]
mod tests;
