//! The native landing page: actual shortcut, daily progress and recent local
//! history. Both history and numeric summaries arrive from the storage worker.
use crate::pipeline::PipelineStatus;
use crate::storage::{EntryKey, StorageCmd, StorageHandle};
use crate::theme;
use crate::ui::{format, insights_cache::InsightsCache, pages::Page};
use egui::{RichText, Ui};
use hark_config::Settings;
use hark_store::Entry;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const COPY_FEEDBACK: Duration = Duration::from_millis(800);

pub struct HomePage {
    insights: InsightsCache,
    recent: Vec<Entry>,
    generation: Option<u64>,
    pending: Option<Receiver<Result<Vec<Entry>, String>>>,
    error: Option<String>,
    copied: Option<(EntryKey, Instant)>,
}

impl HomePage {
    pub fn new() -> Self {
        Self {
            insights: InsightsCache::new(),
            recent: Vec::new(),
            generation: None,
            pending: None,
            error: None,
            copied: None,
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        settings: &Settings,
        status: &PipelineStatus,
        storage: Option<&StorageHandle>,
        unavailable: Option<&str>,
    ) -> Option<Page> {
        let mut target = None;
        let copied = self.copied_entry(ui.ctx(), Instant::now());
        if let Some(storage) = storage {
            self.insights.refresh(ui.ctx(), storage, 1, false);
            self.refresh_recent(storage);
        }
        egui::ScrollArea::vertical()
            .id_salt("home-content")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.heading("Make room for your next idea.");
                ui.label(RichText::new(format::date(jiff::Timestamp::now().as_millisecond(), &self.insights.tz)).weak());
                ui.add_space(theme::SECTION_GAP);
                egui::Frame::new()
                    .fill(theme::tint(ui.visuals()))
                    .corner_radius(theme::SURFACE_RADIUS)
                    .inner_margin(theme::HERO_PADDING)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(RichText::new("LESS TYPING. MORE THINKING.").small().weak());
                        ui.add_space(theme::ROW_GAP);
                        ui.label(RichText::new("Your thoughts,\nin your own words.").font(theme::hero_font()));
                        ui.add_space(theme::ROW_GAP);
                        ui.label("Hold your shortcut, speak naturally, and release.\nHark puts the words wherever you’re working.");
                        ui.add_space(theme::SECTION_GAP);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(hark_hotkey::pretty_chord(&settings.hotkey.ptt_key)).monospace().strong());
                            let hint = if settings.hotkey.hands_free {
                                "Hold to talk, or double-tap to talk hands-free"
                            } else {
                                "Hold to talk · release to insert"
                            };
                            ui.label(RichText::new(hint).small().weak());
                            if ui.button("Edit shortcut").clicked() {
                                target = Some(Page::Settings);
                            }
                        });
                        status_line(ui, status);
                    });
                ui.add_space(theme::SECTION_GAP);
                if let Some(data) = &self.insights.data {
                    ui.horizontal_wrapped(|ui| {
                        summary(ui, &format::count(data.period.words), "words recorded today");
                        summary(ui, &data.period.estimated_saved_ms().map(format::duration).unwrap_or_else(|| "—".into()), "saved, estimated");
                        summary(ui, &format::plural(data.current_streak.into(), "day"), "current streak");
                        if ui.button("View insights").clicked() {
                            target = Some(Page::Stats);
                        }
                    });
                    if !data.coverage.period_complete {
                        ui.label(RichText::new("Partial day: activity before detailed tracking began may be missing.").small().weak());
                    }
                } else if let Some(error) = &self.insights.error {
                    ui.label(RichText::new(error).color(theme::danger(ui.visuals())));
                    if ui.button("Retry insights").clicked() { self.insights.retry(); }
                }
                ui.add_space(theme::SECTION_GAP);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Fresh from your thoughts").text_style(theme::subheading()));
                    if ui.button("All history").clicked() { target = Some(Page::History); }
                });
                ui.add_space(theme::ROW_GAP);
                if storage.is_none() {
                    ui.label(unavailable.unwrap_or("Local history is unavailable."));
                } else if let Some(error) = &self.error {
                    ui.label(RichText::new(error).color(theme::danger(ui.visuals())));
                    if ui.button("Retry history").clicked() { self.generation = None; }
                } else if self.pending.is_some() {
                    ui.label("Loading recent dictations…");
                } else if self.recent.is_empty() {
                    ui.label(if settings.history.capture { "Your next thought starts here. Dictate into any text field to see it here." } else { "History capture is off. Your numeric stats still update." });
                } else if let Some(storage) = storage {
                    for entry in &self.recent {
                        let key = EntryKey::from(entry);
                        ui.push_id(key, |ui| {
                            ui.separator();
                            ui.add_space(theme::GAP);
                            let preview: String = entry.final_text.chars().take(240).collect();
                            ui.label(if entry.final_text.chars().count() > 240 { format!("{preview}…") } else { preview });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(format!("{} · {} · {} · {}", format::relative_time(entry.ts_ms, jiff::Timestamp::now().as_millisecond()), entry.stt_model, entry.voice, entry.cleanup_model.as_deref().unwrap_or("no separate cleanup"))).small().weak());
                                if ui.button(if copied == Some(key) { "Copied" } else { "Copy" }).clicked() {
                                    ui.ctx().copy_text(entry.final_text.clone());
                                    self.copied = Some((key, Instant::now() + COPY_FEEDBACK));
                                    ui.ctx().request_repaint();
                                }
                                if ui.button("Delete").clicked() { storage.send(StorageCmd::DeleteEntry(key)); }
                            });
                            ui.add_space(theme::ROW_GAP);
                        });
                    }
                }
                ui.add_space(theme::SECTION_GAP);
                ui.label(RichText::new("Saved on this device. Cloud dictation uses your chosen provider.").small().weak());
            });
        target
    }

    /// A brief acknowledgement, even if the user leaves Home and returns later.
    fn copied_entry(&mut self, ctx: &egui::Context, now: Instant) -> Option<EntryKey> {
        let (id, until) = self.copied?;
        if now >= until {
            self.copied = None;
            return None;
        }
        ctx.request_repaint_after(until - now);
        Some(id)
    }

    fn refresh_recent(&mut self, storage: &StorageHandle) {
        let generation = storage.dictation_generation();
        if self.generation != Some(generation) {
            let (reply, rx) = mpsc::channel();
            self.pending = Some(rx);
            self.error = None;
            self.recent.clear();
            self.generation = Some(generation);
            storage.send(StorageCmd::GetRecentEntries { reply });
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Ok(entries)) => {
                    self.recent = entries;
                    self.pending = None;
                }
                Ok(Err(error)) => {
                    self.error = Some(error);
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => {
                    self.error = Some("The storage worker is unavailable.".into());
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }
}

fn summary(ui: &mut Ui, value: &str, label: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(value).size(theme::TITLE_SIZE));
        ui.label(RichText::new(label).small().weak());
    });
    ui.add_space(theme::ROW_GAP);
}

/// The icon is tinted by state, in status colors (never a category hue). The
/// icon and the words carry the state on their own; the tint only adds to it.
fn status_line(ui: &mut Ui, status: &PipelineStatus) {
    let v = ui.visuals();
    let (icon, color, text) = match status {
        PipelineStatus::Idle => (theme::icons::CHECK, theme::success(v), "Ready to dictate"),
        PipelineStatus::Recording => (theme::icons::MICROPHONE, theme::accent(v), "Listening…"),
        PipelineStatus::HandsFree => (
            theme::icons::MICROPHONE,
            theme::accent(v),
            "Listening… Tap your shortcut to stop, or press Esc to discard",
        ),
        PipelineStatus::Processing => (
            theme::icons::CIRCLE_NOTCH,
            theme::accent(v),
            "Processing your words…",
        ),
        PipelineStatus::LoadingModel => (
            theme::icons::CIRCLE_NOTCH,
            theme::accent(v),
            "Loading on-device model…",
        ),
        PipelineStatus::Errored { detail, .. } | PipelineStatus::Stopped { detail, .. } => {
            (theme::icons::WARNING, theme::warning(v), detail.as_str())
        }
        PipelineStatus::Hint { detail, microphone } => (
            super::footer::hint_icon(*microphone),
            theme::accent(v),
            detail.as_str(),
        ),
    };
    ui.add_space(theme::GAP);
    ui.label(theme::hued_icon_label_job(ui.style(), icon, text, color));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::insights_tests::{
        encrypted_worker, meeting_segment, record_command, start_meeting, wait_for_worker,
    };
    use jiff::tz::{Offset, TimeZone};

    #[test]
    fn copy_confirmation_schedules_its_own_expiry_and_clears_after_time_away() {
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel();
        ctx.set_repaint_observer(move |info| tx.send(info.delay).unwrap());
        let mut home = HomePage::new();
        let now = Instant::now();
        let key = EntryKey { id: 42, ts_ms: 123 };
        home.copied = Some((key, now + COPY_FEEDBACK));
        assert_eq!(home.copied_entry(&ctx, now), Some(key));
        assert_eq!(rx.try_recv().unwrap(), COPY_FEEDBACK);
        assert_eq!(home.copied_entry(&ctx, now + Duration::from_secs(60)), None);
        assert!(home.copied.is_none());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn warmed_home_and_insights_skip_meeting_segment_reads() {
        let ctx = egui::Context::default();
        let (_dir, mut storage) = encrypted_worker(ctx.clone());
        let (worker, commands) = storage.intercept_commands();
        let mut home = HomePage::new();
        let mut insights = InsightsCache::new();
        // Keep the test well away from the cache's local-midnight rollover.
        let utc_hour = jiff::Timestamp::now()
            .to_zoned_datetime(TimeZone::UTC)
            .hour();
        let time_zone = TimeZone::fixed(Offset::constant(12 - utc_hour));
        home.insights.tz = time_zone.clone();
        insights.tz = time_zone;

        let refresh = |home: &mut HomePage, insights: &mut InsightsCache, expected| {
            home.insights.refresh(&ctx, &storage, 1, false);
            home.refresh_recent(&storage);
            let home_requests: Vec<_> = commands.try_iter().collect();
            insights.refresh(&ctx, &storage, 7, false);
            let insights_requests: Vec<_> = commands.try_iter().collect();
            assert_eq!([home_requests.len(), insights_requests.len()], expected);
            for command in home_requests.into_iter().chain(insights_requests) {
                worker.send(command).unwrap();
            }
        };
        let assert_content = |home: &HomePage, insights: &InsightsCache, count, latest| {
            assert!(home.pending.is_none());
            assert_eq!(home.recent[0].final_text, latest);
            assert_eq!(
                home.insights.data.as_ref().unwrap().period.dictations,
                count
            );
            assert_eq!(insights.data.as_ref().unwrap().period.dictations, count);
        };

        worker.send(start_meeting()).unwrap();
        worker.send(record_command(0, 100)).unwrap();
        wait_for_worker(&worker);
        refresh(&mut home, &mut insights, [2, 1]);
        wait_for_worker(&worker);
        refresh(&mut home, &mut insights, [0, 0]);
        assert_content(&home, &insights, 1, "final 0");

        let shared_before = storage.generation();
        worker.send(meeting_segment()).unwrap();
        wait_for_worker(&worker);
        assert_eq!(storage.generation(), shared_before + 1);
        refresh(&mut home, &mut insights, [0, 0]);
        assert_content(&home, &insights, 1, "final 0");

        worker.send(record_command(1, 100)).unwrap();
        wait_for_worker(&worker);
        refresh(&mut home, &mut insights, [2, 1]);
        wait_for_worker(&worker);
        refresh(&mut home, &mut insights, [0, 0]);
        assert_content(&home, &insights, 2, "final 1");
    }
}
