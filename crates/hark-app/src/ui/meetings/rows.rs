//! Skips laying out transcript lines nobody can see. A 3 h meeting is ~2,500
//! wrapped lines, and laying out all of them costs ~18 ms per frame. Lines
//! vary in height, so each one's size is measured when it is drawn and kept,
//! not computed (`ScrollArea::show_rows` needs one height for all).

use egui::{FontFamily, FontId, TextStyle, Ui, Vec2};
use std::collections::BTreeMap;

/// Everything outside a line's own content that can change its size.
#[derive(PartialEq)]
struct LayoutKey {
    pixels_per_point: f32,
    spacing: egui::style::Spacing,
    text_styles: BTreeMap<TextStyle, FontId>,
    fonts: BTreeMap<FontFamily, Vec<String>>,
    /// Fallback fonts found so far: a new one resizes lines that lacked glyphs.
    fallback_fonts: usize,
}

impl LayoutKey {
    fn of(ui: &Ui) -> Self {
        let (fonts, fallback_fonts) =
            ui.fonts(|f| (f.definitions().families.clone(), f.discovered_fonts().len()));
        LayoutKey {
            pixels_per_point: ui.pixels_per_point(),
            spacing: ui.spacing().clone(),
            text_styles: ui.style().text_styles.clone(),
            fonts,
            fallback_fonts,
        }
    }
}

#[derive(Default)]
pub(super) struct MeasuredRows {
    /// Each line's size when last drawn (`None`: not drawn at this layout).
    sizes: Vec<Option<Vec2>>,
    width: f32,
    key: Option<LayoutKey>,
}

impl MeasuredRows {
    pub fn clear(&mut self) {
        self.sizes.clear();
    }

    /// Call once per frame, before the rows: forgets every size when the
    /// width, fonts, scale or number of rows changed.
    pub fn begin(&mut self, ui: &Ui, rows: usize) {
        let width = ui.available_width();
        let key = Some(LayoutKey::of(ui));
        if self.sizes.len() != rows || (self.width - width).abs() > 0.5 || self.key != key {
            self.sizes.clear();
            self.sizes.resize(rows, None);
            self.width = width;
            self.key = key;
        }
    }

    /// Keep known sizes when rows were inserted between frames. `old_index`
    /// yields, per row now, where it was before (`None`: a new row).
    pub fn remap(&mut self, old_index: impl Iterator<Item = Option<usize>>) {
        self.sizes = old_index
            .map(|old| self.sizes.get(old?).copied().flatten())
            .collect();
    }

    /// Take up row `i`'s space without drawing it when it is outside the
    /// visible area. On `false` the caller draws it, with exactly one
    /// allocation in `ui` (so later rows keep their ids), and reports
    /// [`Self::measured`]. A row never drawn takes `estimate`; with no
    /// estimate it is drawn wherever it is, to measure it.
    pub fn skip(&self, ui: &mut Ui, i: usize, estimate: Option<Vec2>) -> bool {
        let Some(size) = self.sizes[i].or(estimate) else {
            return false;
        };
        let visible = ui.clip_rect();
        let top = ui.cursor().top();
        let hidden = top > visible.bottom() || top + size.y < visible.top();
        if hidden {
            ui.allocate_space(size);
        }
        hidden
    }

    pub fn measured(&mut self, i: usize, size: Vec2) {
        self.sizes[i] = Some(size);
    }

    #[cfg(test)]
    pub fn sizes_mut(&mut self) -> &mut Vec<Option<Vec2>> {
        &mut self.sizes
    }
}
