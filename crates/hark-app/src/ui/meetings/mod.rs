//! The Meetings page (plan §4.7): start/stop and the live transcript while a
//! meeting records, then the list of past meetings and their detail (notes,
//! transcript, speakers, sharing).
//!
//! Queries go through the UI's reader connection and are cached on the
//! storage write generation, like History, so idle frames never touch the
//! database. Searches run on the search thread instead (`live_search.rs`).
//! Every write goes to the storage worker.

mod assign;
mod detail;
mod live;
mod notes;
mod rows;
#[cfg(test)]
mod search_tests;
mod share;
mod speakers;
mod transcript;

use crate::meeting::{MeetingController, MeetingStatus};
use crate::storage::StorageHandle;
use crate::theme;
use crate::ui::live_search::LiveSearch;
use crate::ui::{format, widgets};
use egui::{RichText, ScrollArea, TextEdit, Ui};
use hark_config::{AutoDetect, Settings};
use hark_store::MeetingSummary;
use jiff::tz::TimeZone;
pub(crate) use share::write_private_file;
pub(in crate::ui) use share::{ask_path, open_meetings_folder};

/// What the page asks of the app (settings live outside it).
pub enum PageIntent {
    OpenSettings,
    /// The first-run consent notice was acknowledged.
    AcknowledgeConsent,
}

/// Plan §4.7: an optional line the user can paste into the meeting chat.
const ANNOUNCEMENT: &str = "I'm using Hark to transcribe this meeting.";

pub struct MeetingsPage {
    search: String,
    list: Vec<MeetingSummary>,
    /// The search the list answers. While another one runs, the list stays as
    /// it was.
    list_query: String,
    /// The write generation the list was last checked against.
    list_generation: Option<u64>,
    live: LiveSearch<String, Vec<MeetingSummary>>,
    fetch_error: Option<String>,
    selected: Option<String>,
    detail: detail::DetailView,
    live_pane: live::LivePane,
    tz: TimeZone,
}

impl MeetingsPage {
    /// A save dialog or encoder may outlive the page that started it.
    /// The app polls it even while Settings or another page is open.
    pub(crate) fn poll_exports(&mut self) {
        self.detail.sharing.poll(self.selected.as_deref());
    }

    pub(crate) fn restart_blocker(&self) -> Option<&'static str> {
        if self.detail.sharing.is_running() {
            return Some("Wait for meeting sharing to finish before restarting.");
        }
        // Back or deletion closes the editor. Switching pages keeps it open.
        self.selected.as_ref()?;
        if self.detail.sharing.editing_excerpt() {
            return Some("Save or cancel the excerpt in Meetings before restarting.");
        }
        self.detail
            .has_unsaved_edits()
            .then_some("Finish editing the meeting before restarting.")
    }

    pub fn new() -> Self {
        MeetingsPage {
            search: String::new(),
            list: Vec::new(),
            list_query: String::new(),
            list_generation: None,
            live: LiveSearch::new(),
            fetch_error: None,
            selected: None,
            detail: detail::DetailView::default(),
            live_pane: live::LivePane::default(),
            tz: TimeZone::system(),
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        meetings: &mut MeetingController,
        settings: &Settings,
        storage: Option<&StorageHandle>,
        storage_error: Option<&str>,
    ) -> Option<PageIntent> {
        self.detail.poll();
        let mut intent = None;
        ScrollArea::vertical()
            .id_salt("meetings-page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(theme::SHADOW_MARGIN)
                    .show(ui, |ui| {
                        intent = self.body(ui, meetings, settings, storage, storage_error);
                    });
            });
        intent
    }

    fn body(
        &mut self,
        ui: &mut Ui,
        meetings: &mut MeetingController,
        settings: &Settings,
        storage: Option<&StorageHandle>,
        storage_error: Option<&str>,
    ) -> Option<PageIntent> {
        let mut intent = None;
        if let (Some(id), Some(storage)) = (self.selected.clone(), storage) {
            if self.detail.show(ui, storage, &id, &self.tz, meetings) {
                self.selected = None;
            }
            return None;
        }

        if settings.meeting.consent_reminder && !settings.meeting.consent_acknowledged {
            intent = consent_notice(ui);
            ui.add_space(theme::SECTION_GAP);
        }
        intent = self
            .control_card(ui, meetings, settings.meeting.auto_detect)
            .or(intent);
        ui.add_space(theme::SECTION_GAP);

        let Some(storage) = storage else {
            widgets::empty_state(
                ui,
                theme::icons::WARNING,
                "Meetings cannot be saved.",
                storage_error.unwrap_or("The local database could not be opened."),
            );
            return intent;
        };
        self.refresh(storage);
        self.list_view(ui, meetings);
        intent
    }

    /// Start/stop, the live pane, and notices.
    fn control_card(
        &mut self,
        ui: &mut Ui,
        meetings: &mut MeetingController,
        detect: AutoDetect,
    ) -> Option<PageIntent> {
        let mut intent = None;
        theme::card(ui, |ui| match meetings.status().clone() {
            MeetingStatus::Unavailable(why) => {
                ui.horizontal(|ui| {
                    ui.label(
                        theme::icon_text(theme::icons::WARNING).color(theme::warning(ui.visuals())),
                    );
                    ui.label(why);
                });
                if ui.button("Meeting settings").clicked() {
                    intent = Some(PageIntent::OpenSettings);
                }
            }
            MeetingStatus::Idle => {
                ui.horizontal(|ui| {
                    if ui
                        .add(theme::primary_button(ui.visuals(), "Start meeting notes"))
                        .clicked()
                    {
                        meetings.start_manual();
                    }
                    ui.label(RichText::new(detect_line(detect)).small().weak());
                    // The setting lives in Settings, not here: say where, and go there.
                    if ui.link(RichText::new("Meeting settings").small()).clicked() {
                        intent = Some(PageIntent::OpenSettings);
                    }
                });
                ui.label(
                    RichText::new(
                        "Use headphones: on speakers, the microphone also picks up the other side.",
                    )
                    .small()
                    .weak(),
                );
            }
            MeetingStatus::Recording {
                started_ms,
                system_audio,
                ..
            } => {
                ui.horizontal(|ui| {
                    ui.label(
                        theme::icon_text(theme::icons::MICROPHONE)
                            .color(theme::danger(ui.visuals())),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Taking meeting notes since {}",
                            local_clock(started_ms, &self.tz)
                        ))
                        .strong(),
                    );
                    if ui.button("Stop").clicked() {
                        meetings.stop();
                    }
                });
                if let Some((at_ms, app)) = meetings.auto_stop() {
                    let app = app.to_string();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            theme::icon_text(theme::icons::CLOCK)
                                .color(theme::warning(ui.visuals())),
                        );
                        ui.label(format!(
                            "{app} ended the call. Notes stop at {}.",
                            local_clock_seconds(at_ms, &self.tz)
                        ));
                        if ui
                            .add(theme::primary_button(ui.visuals(), "Stop now"))
                            .clicked()
                        {
                            meetings.stop();
                        }
                    });
                }
                if !system_audio {
                    widgets::small_warning(ui, "Only your microphone is being recorded.");
                }
                let (id, lines) = meetings.live();
                self.live_pane.show(ui, id, lines);
            }
        });
        let finishing = meetings.finishing().len();
        if finishing > 0 {
            ui.add_space(theme::GAP);
            ui.horizontal(|ui| {
                ui.label(
                    theme::icon_text(theme::icons::SPINNER).color(theme::accent(ui.visuals())),
                );
                ui.label(RichText::new(processing_line(finishing)).small().weak());
            });
        }
        if !meetings.notices().is_empty() {
            ui.add_space(theme::GAP);
            let mut dismiss = false;
            theme::card(ui, |ui| {
                for notice in meetings.notices() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            theme::icon_text(theme::icons::WARNING)
                                .color(theme::warning(ui.visuals())),
                        );
                        ui.label(RichText::new(notice).small());
                    });
                }
                dismiss = ui.small_button("Dismiss").clicked();
            });
            if dismiss {
                meetings.dismiss_notices();
            }
        }
        intent
    }

    fn refresh(&mut self, storage: &StorageHandle) {
        let generation = storage.generation();
        let query = self.search.trim().to_string();
        if query.is_empty() {
            // Read here and now: waiting for the search thread would show the
            // last search's misses as "No meetings yet."
            self.live.stop();
            if self.list_generation == Some(generation) && self.list_query.is_empty() {
                return;
            }
            match storage.reader().meetings(None) {
                Ok(list) => {
                    self.list = list;
                    self.fetch_error = None;
                }
                Err(e) => {
                    self.fetch_error = Some(format!("The local database returned an error: {e}"))
                }
            }
            self.list_query = query;
            self.list_generation = Some(generation);
            return;
        }
        let landed = self.live.poll(query.clone(), generation, |query| {
            storage.search().meetings(query)
        });
        if let Some(landed) = landed {
            match landed.result {
                Ok(list) => {
                    self.list = list;
                    self.fetch_error = None;
                }
                Err(e) => self.fetch_error = Some(e),
            }
            self.list_query = query;
            self.list_generation = Some(landed.generation);
        }
        // The search that includes the newest writes is still running, but a
        // meeting deleted meanwhile must not stay clickable until it is done.
        if self.list_generation != Some(generation) {
            let reader = storage.reader();
            let mut failed = None;
            self.list.retain(|m| {
                reader.meeting_exists(&m.id).unwrap_or_else(|e| {
                    failed = Some(format!("The local database returned an error: {e}"));
                    false
                })
            });
            if failed.is_some() {
                self.fetch_error = failed;
            }
            self.list_generation = Some(generation);
        }
    }

    /// The list does not answer what is in the search box yet.
    fn waiting(&self) -> bool {
        self.list_query != self.search.trim()
    }

    fn list_view(&mut self, ui: &mut Ui, meetings: &MeetingController) {
        ui.horizontal(|ui| {
            let response = ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text("Search meetings")
                    .desired_width(theme::TOOLBAR_SEARCH_WIDTH),
            );
            if response.changed() {
                // `refresh` already ran this frame.
                ui.ctx().request_repaint();
            }
            if self.waiting() {
                ui.label(RichText::new("Searching…").small().weak());
            }
        });
        ui.add_space(theme::GAP);
        if let Some(error) = &self.fetch_error {
            widgets::empty_state(ui, theme::icons::WARNING, "Meetings cannot be read.", error);
            return;
        }
        if self.list.is_empty() && (self.waiting() || self.live.searching()) {
            // Not "No matches." until a finished search says so.
            widgets::empty_state(
                ui,
                theme::icons::MAGNIFYING_GLASS,
                "Searching…",
                "Search covers titles and what was said.",
            );
            return;
        }
        if self.list.is_empty() {
            let (title, caption) = if self.search.trim().is_empty() {
                (
                    "No meetings yet.",
                    "Start meeting notes above, or from the tray, when a call begins.",
                )
            } else {
                ("No matches.", "Search covers titles and what was said.")
            };
            widgets::empty_state(ui, theme::icons::MAGNIFYING_GLASS, title, caption);
            return;
        }
        for m in &self.list {
            let recording =
                matches!(meetings.status(), MeetingStatus::Recording { id, .. } if *id == m.id);
            let finishing = meetings.finishing().contains(&m.id);
            let card = theme::card(ui, |ui| {
                ui.label(RichText::new(title_of(m)).strong());
                widgets::caption(ui, meta_line(m, &self.tz, recording, finishing));
            });
            // A search can replace this row between pointer down and up.
            let id = ui.make_persistent_id(("meeting-card", &m.id));
            if ui
                .interact(card.response.rect, id, egui::Sense::click())
                .clicked()
            {
                self.selected = Some(m.id.clone());
            }
            ui.add_space(theme::GAP);
        }
    }
}

fn consent_notice(ui: &mut Ui) -> Option<PageIntent> {
    let mut intent = None;
    theme::card(ui, |ui| {
        ui.label(RichText::new("Before you record").strong());
        ui.label(
            "Some places require everyone's consent to record a call. Hark records your \
             microphone and the other participants' audio on this device. Let people know.",
        );
        ui.horizontal(|ui| {
            if ui.button("Copy an announcement line").clicked() {
                // Plain clipboard copy, never the injection stash/restore path
                // (that restores the old clipboard and undoes this copy).
                ui.ctx().copy_text(ANNOUNCEMENT.to_string());
            }
            if ui
                .add(theme::primary_button(ui.visuals(), "Got it"))
                .clicked()
            {
                intent = Some(PageIntent::AcknowledgeConsent);
            }
        });
    });
    intent
}

/// What happens when a call starts without a click, so a meeting that began
/// from the prompt (or on its own) is never a surprise.
fn detect_line(detect: AutoDetect) -> &'static str {
    match detect {
        AutoDetect::Off => "Hark never starts notes on its own.",
        AutoDetect::Ask => "When a call takes your mic, Hark asks first.",
        AutoDetect::Auto => "When a call takes your mic, Hark starts notes on its own.",
    }
}

fn title_of(m: &MeetingSummary) -> String {
    match m.title.as_deref().map(str::trim) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => match m.app_hint.as_deref() {
            Some(app) => format!("{} meeting", hark_pipeline::meeting::app_display_name(app)),
            None => "Meeting".to_string(),
        },
    }
}

// Finishing includes re-runs of older recordings as well as new calls.
fn processing_line(count: usize) -> String {
    format!("Processing {}…", format::plural(count as u64, "meeting"))
}

fn meta_line(m: &MeetingSummary, tz: &TimeZone, recording: bool, finishing: bool) -> String {
    let when = format::full_timestamp(m.started_ms, tz);
    let state = if recording {
        " · recording".to_string()
    } else if finishing {
        " · finishing".to_string()
    } else {
        match m.ended_ms {
            Some(end) => format!(" · {}", format::duration(end - m.started_ms)),
            None => String::new(),
        }
    };
    let lines = format::plural(m.segment_count as u64, "line");
    let audio = if m.audio_evicted_ms.is_some() {
        " · audio removed"
    } else {
        ""
    };
    format!("{when}{state} · {lines}{audio}")
}

/// "14:30" in the user's zone (also the tray's "since" time).
pub(crate) fn local_clock(ts_ms: i64, tz: &TimeZone) -> String {
    jiff::Timestamp::from_millisecond(ts_ms)
        .map(|t| {
            t.to_zoned_datetime(tz.clone())
                .strftime("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// "14:30:05" in the user's zone: the pending auto-stop time, where the
/// seconds are the point.
pub(crate) fn local_clock_seconds(ts_ms: i64, tz: &TimeZone) -> String {
    jiff::Timestamp::from_millisecond(ts_ms)
        .map(|t| {
            t.to_zoned_datetime(tz.clone())
                .strftime("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}
