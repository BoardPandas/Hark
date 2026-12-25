//! A history row shows a final-text preview, delivery and provider chips,
//! timing and model information, and Add, Copy, and Delete actions.
//! Expanding the row reveals the transcript and timing breakdown.

use super::selection::{offers_selection, selection_id, Source};
use super::EntryKey;
use crate::theme;
use crate::ui::format;
use crate::ui::selectable::{selectable_text, Click, Selection};
use egui::{Align, Id, Label, Layout, RichText, Sense, Ui};
use hark_store::Entry;
use jiff::tz::TimeZone;

/// What the user did to a row this frame; the page applies it after the
/// list loop (it cannot mutate state while iterating the cache).
pub enum Action {
    Toggle(EntryKey),
    Copy(EntryKey),
    Delete(EntryKey),
    /// Hand the selected transcript span to the Spellbook as a starting point.
    AddTerm(String),
}

/// Animation key for a row's "Copied" fade.
pub fn copied_id(key: EntryKey) -> Id {
    Id::unique(("history-copied", key))
}

/// Preview length: roughly two wrapped lines at the list column width.
pub(super) const PREVIEW_CHARS: usize = 160;

/// Per-row display state. Grouped because a row renderer accumulates these
/// faster than a parameter list stays readable.
pub struct RowView<'a> {
    pub expanded: bool,
    pub copied: bool,
    /// The snapped Spellbook term this row's live selection covers, if any.
    /// Computed by the page: the action cluster is laid out above the
    /// transcript that owns the selection, so the row cannot derive it itself.
    pub selected: Option<&'a str>,
}

fn disabled_add_hint(entry: &Entry) -> &'static str {
    if offers_selection(entry) {
        "Drag across a misheard word or phrase in this entry to add it to your Spellbook"
    } else {
        "Add to Spellbook is unavailable for invocations."
    }
}

pub fn show(
    ui: &mut Ui,
    entry: &Entry,
    view: RowView<'_>,
    now_ms: i64,
    tz: &TimeZone,
    selection: &mut Option<Selection>,
) -> Option<Action> {
    let RowView {
        expanded,
        copied,
        selected,
    } = view;
    let key = EntryKey::from(entry);
    let mut action = None;
    ui.add_space(theme::GAP);
    let timestamp_column = ui.available_width() > theme::SETTINGS_BREAKPOINT;
    ui.horizontal_top(|ui| {
        if timestamp_column {
            ui.allocate_ui(
                egui::vec2(theme::CONTROL_HEIGHT * 2.0, theme::CONTROL_HEIGHT),
                |ui| {
                    ui.label(
                        RichText::new(format::relative_time(entry.ts_ms, now_ms))
                            .small()
                            .weak(),
                    );
                },
            );
        }
        // Reserve space for Add, Copy, Delete, and the "Copied" label.
        let text_width = (ui.available_width() - theme::LIST_ACTIONS_WIDTH).max(120.0);
        ui.vertical(|ui| {
            ui.set_width(text_width);
            let shown = Source::Final.shown(entry);
            let text_response = if offers_selection(entry) {
                // A drag selects; a plain click still toggles the row.
                selectable_text(
                    ui,
                    selection_id(key, Source::Final),
                    &shown,
                    selection,
                    Click::PassesThrough,
                )
            } else {
                ui.add(Label::new(RichText::new(&shown)).sense(Sense::click()))
            };
            let response =
                text_response.on_hover_text(if expanded { "Collapse" } else { "Show details" });
            if response.clicked() {
                action = Some(Action::Toggle(key));
            }
            ui.add_space(theme::GAP);
            ui.horizontal_wrapped(|ui| {
                for (hue, glyph, text) in chips(entry) {
                    theme::chip(ui, hue, glyph, text);
                }
                if !timestamp_column {
                    ui.label(
                        RichText::new(format::relative_time(entry.ts_ms, now_ms))
                            .small()
                            .weak(),
                    );
                }
                ui.label(RichText::new(caption(entry)).small().weak());
            });
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if ui
                .add(egui::Button::new(theme::icon_text(theme::icons::TRASH)).frame(false))
                .on_hover_text("Delete entry")
                .clicked()
            {
                action = Some(Action::Delete(key));
            }
            // Enabled only with a live selection in THIS row's transcript, so
            // the button explains itself: it is dead until there is something
            // for it to act on.
            let add = ui
                .add_enabled(
                    selected.is_some(),
                    egui::Button::new(theme::icon_text(theme::icons::BOOK_OPEN)).frame(false),
                )
                .on_hover_text(format!(
                    "Add \u{201C}{}\u{201D} to your Spellbook",
                    selected.unwrap_or_default()
                ))
                // `on_hover_text` is silent on a disabled widget, and the
                // disabled state is the one that has to explain itself.
                .on_disabled_hover_text(disabled_add_hint(entry));
            theme::focus_ring(ui, &add);
            if let (true, Some(term)) = (add.clicked(), selected) {
                action = Some(Action::AddTerm(term.to_string()));
            }
            if ui
                .add(egui::Button::new(theme::icon_text(theme::icons::COPY)).frame(false))
                .on_hover_text("Copy text")
                .clicked()
            {
                action = Some(Action::Copy(key));
            }
            if copied {
                // Fades over ~800 ms; reads correctly with animation ignored
                // too, since the affirmation simply stays until it clears.
                let alpha = ui.ctx().animate_value_with_time(copied_id(key), 0.0, 0.8);
                if alpha > 0.02 {
                    ui.label(
                        RichText::new("Copied")
                            .small()
                            .color(theme::success(ui.visuals()).gamma_multiply(alpha)),
                    );
                }
            }
        });
    });
    if expanded {
        details(ui, entry, tz, selection);
    }
    theme::fading_rule(ui, theme::ROW_GAP);
    action
}

/// Expanded detail (a surface panel): the raw transcript exactly as the
/// provider returned it, the timing breakdown, and the full timestamp with
/// the provider label (disappointing output must have an obvious cause).
fn details(ui: &mut Ui, entry: &Entry, tz: &TimeZone, selection: &mut Option<Selection>) {
    ui.add_space(4.0);
    theme::card(ui, |ui| {
        // Naming the trigger explains why the entry reads nothing like the
        // raw transcript directly below it.
        if let Some(trigger) = &entry.invocation {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    theme::icon_text(theme::icons::LIGHTNING)
                        .small()
                        .color(theme::accent(ui.visuals())),
                );
                ui.label(
                    RichText::new(format!("Invocation \u{201C}{trigger}\u{201D} fired"))
                        .small()
                        .weak(),
                );
            });
            ui.add_space(2.0);
        }
        ui.label(
            RichText::new(raw_heading(entry))
                .size(theme::META_SIZE)
                .weak(),
        );
        // The row's Add button uses the selection snapped to whole Spellbook tokens.
        let raw = Source::Raw.shown(entry);
        if offers_selection(entry) {
            selectable_text(
                ui,
                selection_id(entry.into(), Source::Raw),
                &raw,
                selection,
                Click::SelectsWord,
            );
            ui.label(
                RichText::new(
                    "Drag across a misheard name above, then press the book button on this \
                     entry to add it to your Spellbook.",
                )
                .small()
                .weak(),
            );
        } else {
            ui.label(RichText::new(&raw));
        }
        ui.add_space(4.0);
        ui.label(RichText::new(timing_line(entry)).monospace().small());
        ui.label(
            RichText::new(format!(
                "{} · {}",
                format::full_timestamp(entry.ts_ms, tz),
                entry.stt_provider
            ))
            .small()
            .weak(),
        );
    });
}

/// Show "Not pasted" first when delivery failed, then "Invocation" and the
/// provider when applicable. The invocation label distinguishes canned text
/// from a surprisingly articulate dictation. Every chip carries its own label.
fn chips(entry: &Entry) -> Vec<(theme::Hue, Option<&'static str>, &'static str)> {
    let mut chips = Vec::new();
    // Without this a row the paste never delivered reads like any other.
    if !entry.delivered {
        chips.push((theme::Hue::Gold, None, "Not pasted"));
    }
    if entry.invocation.is_some() {
        chips.push((
            theme::Hue::Rose,
            Some(theme::icons::LIGHTNING),
            "Invocation",
        ));
    }
    if let Some((hue, name)) = theme::provider_chip(&entry.stt_provider) {
        chips.push((hue, None, name));
    }
    chips
}

/// Voice and model, plus the provider when no chip names it.
fn caption(entry: &Entry) -> String {
    let base = if theme::provider_chip(&entry.stt_provider).is_some() {
        format!("{} · {}", entry.voice, entry.stt_model)
    } else {
        format!(
            "{} · {} · {}",
            entry.voice, entry.stt_provider, entry.stt_model
        )
    };
    match &entry.cleanup_model {
        Some(model) if entry.cleanup_ms.is_some() => format!("{base} · {model}"),
        _ => base,
    }
}

/// Gemini's SMART mode returns only its tidied text, so that is all `raw_text`
/// can hold. Calling it a raw transcript sent a user looking for words that
/// had never been recorded.
fn raw_heading(entry: &Entry) -> &'static str {
    if entry.voice == "smart" {
        "GEMINI SMART TEXT · NOT VERBATIM"
    } else {
        "RAW TRANSCRIPT"
    }
}

/// "stt 400 ms · cleanup 300 ms (gpt-5-nano) · total 800 ms"; the cleanup
/// segment appears only when a cleanup response actually shaped the text.
fn timing_line(entry: &Entry) -> String {
    match (entry.cleanup_ms, &entry.cleanup_model) {
        (Some(ms), Some(model)) => format!(
            "stt {} ms · cleanup {} ms ({model}) · total {} ms",
            entry.stt_ms, ms, entry.total_ms
        ),
        _ => format!("stt {} ms · total {} ms", entry.stt_ms, entry.total_ms),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(cleanup: bool) -> Entry {
        Entry {
            id: 1,
            ts_ms: 1_000,
            raw_text: "raw".to_string(),
            final_text: "final".to_string(),
            voice: "clean".to_string(),
            stt_provider: "deepgram".to_string(),
            stt_model: "nova-3".to_string(),
            cleanup_model: cleanup.then(|| "gpt-5-nano".to_string()),
            invocation: None,
            stt_ms: 400,
            cleanup_ms: cleanup.then_some(300),
            total_ms: 800,
            delivered: true,
        }
    }

    #[test]
    fn only_selectable_entries_suggest_dragging_to_add_a_term() {
        let mut row = entry(false);
        assert!(disabled_add_hint(&row).contains("Drag"));
        row.invocation = Some("access granted".to_string());
        assert!(disabled_add_hint(&row).contains("unavailable for invocations"));
        assert!(!disabled_add_hint(&row).contains("Drag"));
    }

    #[test]
    fn an_undelivered_row_is_badged_and_a_delivered_one_is_not() {
        assert!(!chips(&entry(false))
            .iter()
            .any(|(_, _, text)| *text == "Not pasted"));
        let mut stranded = entry(false);
        stranded.delivered = false;
        assert_eq!(
            chips(&stranded)[0],
            (theme::Hue::Gold, None, "Not pasted"),
            "the badge leads the meta line"
        );
    }

    #[test]
    fn chips_badge_invocations_and_leave_ordinary_rows_alone() {
        let plain = entry(false);
        let caption_plain = caption(&plain);
        assert!(caption_plain.contains("clean") && caption_plain.contains("nova-3"));
        // The provider is named by its chip, so the caption does not repeat it.
        assert_eq!(chips(&plain), vec![(theme::Hue::Teal, None, "Deepgram")]);
        assert!(!caption_plain.contains("deepgram"), "{caption_plain}");

        let mut fired = entry(false);
        fired.invocation = Some("access granted".to_string());
        let badges = chips(&fired);
        assert_eq!(
            badges[0],
            (
                theme::Hue::Rose,
                Some(theme::icons::LIGHTNING),
                "Invocation"
            )
        );
        // The badge is additive: the usual segments still read the same.
        assert_eq!(caption(&fired), caption_plain);
    }

    #[test]
    fn an_unknown_provider_keeps_its_label_in_the_caption() {
        let mut row = entry(false);
        row.stt_provider = "future-provider".to_string();
        assert!(chips(&row).is_empty());
        assert!(caption(&row).contains("future-provider"));
    }

    #[test]
    fn smart_rows_do_not_claim_a_raw_transcript() {
        assert_eq!(raw_heading(&entry(true)), "RAW TRANSCRIPT");
        let mut smart = entry(false);
        smart.voice = "smart".to_string();
        assert!(raw_heading(&smart).contains("NOT VERBATIM"));
    }

    #[test]
    fn timing_line_names_the_cleanup_model_only_when_it_ran() {
        assert_eq!(
            timing_line(&entry(true)),
            "stt 400 ms · cleanup 300 ms (gpt-5-nano) · total 800 ms"
        );
        assert_eq!(timing_line(&entry(false)), "stt 400 ms · total 800 ms");
    }
}
