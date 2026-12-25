//! One meeting: title, notes (with tickable action items), speakers, the
//! transcript, sharing, and delete. Cached on (write generation, id).

use super::assign::Assignments;
use super::notes;
use super::share::{self, Sharing};
use super::speakers::SpeakersCard;
use super::transcript::TranscriptView;
use crate::meeting::RerunStatus;
use crate::storage::meetings::{roster_of, MeetingCmd};
use crate::storage::{StorageCmd, StorageHandle};
use crate::theme;
use crate::ui::{format, widgets};
use egui::{RichText, TextEdit, Ui};
use hark_meeting::Roster;
use hark_store::MeetingDetail;
use hark_voice::MeetingNotes;
use jiff::tz::TimeZone;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct DetailView {
    /// (generation, id) the cache reflects.
    key: Option<(u64, String)>,
    detail: Option<MeetingDetail>,
    /// Built with `detail`, on the same cache key: labels and colors.
    roster: Option<Roster>,
    /// As stored: speaker tokens, never names. Ticks are written here.
    notes: Option<MeetingNotes>,
    /// The roster's `(key, default label, display label)` table the notes
    /// render through; built with `roster`.
    note_names: Vec<(String, String, String)>,
    error: Option<String>,
    title: String,
    title_dirty: bool,
    speakers: SpeakersCard,
    transcript: TranscriptView,
    assignments: Assignments,
    confirm: Option<widgets::Confirm>,
    confirm_rerun: Option<widgets::Confirm>,
    pub(super) sharing: Sharing,
    deleting: Option<(String, Receiver<Result<(), String>>)>,
    delete_error: Option<(String, String)>,
    deleted: Option<String>,
    /// Meetings whose notes a move just made stale: rewrite them next frame.
    refresh_due: Vec<String>,
}

impl DetailView {
    pub(super) fn has_unsaved_edits(&self) -> bool {
        self.detail.is_some()
            && (self.title_dirty
                || self
                    .roster
                    .as_ref()
                    .is_some_and(|roster| self.speakers.has_unsaved_edits(roster)))
    }

    pub fn poll(&mut self) {
        let stale = self.assignments.poll();
        self.refresh_due.extend(stale);
        if let Some((id, reply)) = &self.deleting {
            let result = match reply.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("Deletion could not be confirmed because the storage worker is unavailable. Reopen Hark and check the meeting before trying again.".to_string()),
            };
            match result {
                Ok(()) => self.deleted = Some(id.clone()),
                Err(error) => self.delete_error = Some((id.clone(), error)),
            }
            self.deleting = None;
        }
    }

    /// Returns true when the user went back to the list (or deleted it).
    pub fn show(
        &mut self,
        ui: &mut Ui,
        storage: &StorageHandle,
        id: &str,
        tz: &TimeZone,
        meetings: &mut crate::meeting::MeetingController,
    ) -> bool {
        if self.deleted.as_deref() == Some(id) {
            self.deleted = None;
            return true;
        }
        // Read what the storage worker just committed: the request names
        // every line by the speaker it is shown as now.
        for due in std::mem::take(&mut self.refresh_due) {
            if let Ok(Some(fresh)) = storage.reader().meeting(&due) {
                meetings.refresh_notes(notes::request(&fresh));
            }
        }
        self.refresh(storage, id);
        let back = ui.button("‹ All meetings").clicked();
        ui.add_space(theme::GAP);
        if let Some((_, error)) = self
            .delete_error
            .as_ref()
            .filter(|(failed_id, _)| failed_id == id)
        {
            ui.label(RichText::new(error).color(theme::warning(ui.visuals())));
        }
        if self
            .deleting
            .as_ref()
            .is_some_and(|(pending_id, _)| pending_id == id)
        {
            ui.label("Deleting meeting…");
        }
        if let Some(error) = &self.error {
            widgets::empty_state(
                ui,
                theme::icons::WARNING,
                "This meeting cannot be read.",
                error,
            );
            if back {
                // Reopening after a failed read should retry even without a new write.
                self.key = None;
            }
            return back;
        }
        // Taken for the frame and put back at the end, so the helpers below can
        // borrow `self` mutably while reading it.
        let Some(taken) = self.detail.take() else {
            widgets::empty_state(
                ui,
                theme::icons::MAGNIFYING_GLASS,
                "Meeting not found.",
                "It may have been deleted.",
            );
            return back;
        };
        let detail = &taken;

        // Title, editable in place; saved on Enter or focus loss.
        let response = ui.add(
            TextEdit::singleline(&mut self.title)
                .id_salt(("meeting-title", id))
                .font(egui::TextStyle::Heading)
                .desired_width(f32::INFINITY),
        );
        if response.changed() || response.lost_focus() {
            // Once queued on focus loss the storage drain owns the rename.
            self.title_dirty = !response.lost_focus() && self.title.trim() != stored_title(detail);
        }
        if response.lost_focus() && self.title.trim() != stored_title(detail) {
            storage.send(StorageCmd::Meeting(MeetingCmd::Rename {
                id: id.to_string(),
                title: self.title.clone(),
            }));
        }
        ui.label(RichText::new(meta(detail, tz)).small().weak());
        if detail.summary.audio_evicted_ms.is_some() {
            ui.label(
                RichText::new(
                    "Audio removed to stay under your storage cap. The transcript and notes stay.",
                )
                .small()
                .weak(),
            );
        }
        ui.add_space(theme::GAP);

        let mut action = None;
        let running = meetings.finishing().iter().any(|i| i == id);
        let mut busy = running || detail.summary.ended_ms.is_none() || self.deleting.is_some();
        let pass = FinalPassAction::for_meeting(detail);
        let can_retry = !busy
            && meetings.is_available()
            && detail.summary.audio_evicted_ms.is_none()
            && detail.summary.audio_bytes > 0;
        if !can_retry {
            self.confirm_rerun = None;
        }
        ui.horizontal(|ui| {
            action = share::menu(ui, !busy && detail.summary.audio_evicted_ms.is_none());
            if ui
                .add_enabled(can_retry, egui::Button::new(pass.label))
                .clicked()
            {
                self.confirm_rerun = Some(
                    widgets::Confirm::new(pass.title, pass.body, pass.label)
                        .for_transcription(!detail.segments.is_empty()),
                );
            }
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(theme::icon_label_job(
                        ui.style(),
                        theme::icons::TRASH,
                        "Delete",
                    )),
                )
                .clicked()
            {
                self.confirm = Some(widgets::Confirm::new(
                    "Delete this meeting?",
                    "Its notes, transcript and audio are removed from this device.",
                    "Delete meeting",
                ));
            }
        });
        let persisted = status_line(
            detail.summary.transcript_status.as_deref(),
            jiff::Timestamp::now().as_millisecond(),
            tz,
            can_retry.then_some(pass.label),
        );
        show_pass_status(ui, meetings.rerun_status(id), persisted);
        if let Some(confirm) = &mut self.confirm_rerun {
            match confirm.show(ui, "meeting-rerun") {
                Some(true) => {
                    let duration = detail
                        .summary
                        .ended_ms
                        .unwrap_or(detail.summary.started_ms)
                        .saturating_sub(detail.summary.started_ms)
                        .max(0) as u64;
                    meetings.rerun(id, duration, confirm.replaces_transcript());
                    busy = true;
                    self.confirm_rerun = None;
                }
                Some(false) => self.confirm_rerun = None,
                None => {}
            }
        }
        if let Some(status) = self.sharing.status() {
            ui.label(RichText::new(status).small().weak());
        }
        if let Some(action) = action {
            let export = share::export_of(detail, self.notes.as_ref(), &self.title, tz);
            self.sharing
                .run(ui.ctx(), action, id, export, storage.audio_key().cloned());
        }
        self.sharing
            .show(ui.ctx(), id, storage.audio_key().cloned());
        ui.add_space(theme::SECTION_GAP);

        if let (Some(stored), Some(roster)) = (&self.notes, &self.roster) {
            let stale = notes::stale_line(detail, meetings.notes_status(id));
            let names = notes::Names {
                roster,
                table: &self.note_names,
            };
            let action = notes::card(ui, stored, &names, stale);
            if let Some((index, done)) = action.toggled {
                self.tick(storage, id, index, done);
            }
            if action.update {
                meetings.refresh_notes(notes::request(detail));
            }
            ui.add_space(theme::SECTION_GAP);
        }
        if busy {
            self.speakers.reset();
            self.transcript.reset();
        }
        if let Some(roster) = &self.roster {
            let (rename, reassign) = ui
                .add_enabled_ui(!busy, |ui| {
                    let rename = self.speakers.show(ui, roster, &detail.speakers);
                    if let Some(error) = self.assignments.error(id) {
                        ui.label(RichText::new(error).color(theme::warning(ui.visuals())));
                    }
                    (rename, self.transcript.show(ui, detail, roster))
                })
                .inner;
            if let Some((key, name)) = rename {
                storage.send(StorageCmd::Meeting(MeetingCmd::SetSpeakerName {
                    id: id.to_string(),
                    key: key.to_string(),
                    name,
                }));
            }
            if let Some(choice) = reassign {
                self.assignments.send(storage, id, choice);
            }
        }

        if let Some(confirm) = &mut self.confirm {
            match confirm.show(ui, "meeting-delete") {
                Some(true) => {
                    let (reply, receiver) = mpsc::channel();
                    self.deleting = Some((id.to_string(), receiver));
                    self.delete_error = None;
                    self.deleted = None;
                    storage.send(StorageCmd::Meeting(MeetingCmd::Delete {
                        id: id.to_string(),
                        reply,
                    }));
                    self.confirm = None;
                }
                Some(false) => self.confirm = None,
                None => {}
            }
        }
        self.detail = Some(taken);
        back
    }

    fn refresh(&mut self, storage: &StorageHandle, id: &str) {
        let key = (storage.generation(), id.to_string());
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.load(key, storage.reader().meeting(id));
    }

    fn load(
        &mut self,
        key: (u64, String),
        result: Result<Option<MeetingDetail>, hark_store::StoreError>,
    ) {
        // Reset even on a failed first read. A retry for the same id must
        // never treat the previous meeting's state as a local edit.
        if self.key.as_ref().is_none_or(|(_, old)| old != &key.1) {
            self.confirm = None;
            self.confirm_rerun = None;
            self.sharing.reset();
            self.speakers.reset();
            self.transcript.reset();
            self.assignments.clear_error();
            self.detail = None;
            self.notes = None;
            self.roster = None;
            self.note_names.clear();
            self.title.clear();
            self.title_dirty = false;
        }
        match result {
            Ok(detail) => {
                // A scheduled retry can add a transcript while the initial
                // upload dialog is open. Replacement needs its own warning.
                let has_transcript = |d: &MeetingDetail| !d.segments.is_empty();
                if self.detail.as_ref().map(has_transcript) != detail.as_ref().map(has_transcript) {
                    self.confirm_rerun = None;
                }
                // Follow a title generated with the notes unless the user
                // has an edit in progress or a rename still in the queue.
                if self
                    .detail
                    .as_ref()
                    .is_none_or(|old| self.title.trim() == stored_title(old))
                {
                    self.title = detail
                        .as_ref()
                        .map(stored_title)
                        .unwrap_or_default()
                        .to_owned();
                }
                self.notes = detail
                    .as_ref()
                    .and_then(|d| d.notes_json.as_deref())
                    .and_then(|json| MeetingNotes::from_json(json).ok());
                self.roster = detail.as_ref().map(roster_of);
                self.note_names = self
                    .roster
                    .as_ref()
                    .map(Roster::notes_names)
                    .unwrap_or_default();
                self.detail = detail;
                self.error = None;
            }
            Err(e) => {
                self.confirm_rerun = None;
                self.error = Some(e.to_string());
            }
        }
        self.key = Some(key);
    }

    /// A checkbox writes the stored notes, tokens and all, never the rendered
    /// copy: storing that would freeze today's names into the notes.
    fn tick(&mut self, storage: &StorageHandle, id: &str, index: usize, done: bool) {
        let Some(stored) = &mut self.notes else {
            return;
        };
        if let Some(notes_json) = notes::ticked(stored, index, done) {
            storage.send(StorageCmd::Meeting(MeetingCmd::UpdateNotes {
                id: id.to_string(),
                notes_json,
            }));
        }
    }
}

fn stored_title(detail: &MeetingDetail) -> &str {
    detail.summary.title.as_deref().unwrap_or_default().trim()
}

/// The final-pass button: with no transcript to replace, the job is to make
/// one, and the button says so.
struct FinalPassAction {
    label: &'static str,
    title: &'static str,
    body: &'static str,
}

impl FinalPassAction {
    fn for_meeting(detail: &MeetingDetail) -> Self {
        if detail.segments.is_empty() {
            FinalPassAction {
                label: "Transcribe recording",
                title: "Transcribe this recording with Deepgram?",
                body: "Uploads this recording to Deepgram using your key and saves the transcript it returns. Notes and audio stay. Provider usage charges apply.",
            }
        } else {
            FinalPassAction {
                label: "Re-run final pass",
                title: "Re-run the final pass with Deepgram?",
                body: "Uploads this recording to Deepgram using your key. On success, it replaces the transcript and resets speaker names. Your settings control speaker guesses and notes. Audio stays. Provider usage charges apply.",
            }
        }
    }
}

fn show_pass_status(
    ui: &mut Ui,
    manual: Option<&RerunStatus>,
    persisted: Option<(&'static str, String)>,
) {
    match manual {
        Some(RerunStatus::Sending) => {
            widgets::caption(ui, "Sending the recording to Deepgram…");
            return;
        }
        // An unsuccessful manual save leaves the automatic schedule intact.
        // Show both so the next retry time cannot hide the reason it failed.
        Some(RerunStatus::Failed(error)) => widgets::inline_error(ui, error),
        Some(RerunStatus::Complete) if persisted.is_none() => {
            widgets::caption(ui, "Final pass complete. The transcript has been updated.");
        }
        _ => {}
    }
    if let Some((icon, text)) = persisted {
        ui.label(theme::icon_label_job(ui.style(), icon, &text));
    }
}

/// The persisted final-pass status (`meetings.transcript_status`) as an
/// icon and a sentence. `None` when nothing is outstanding or the text is
/// from a newer Hark.
fn status_line(
    stored: Option<&str>,
    now_ms: i64,
    tz: &TimeZone,
    retry_label: Option<&str>,
) -> Option<(&'static str, String)> {
    use hark_pipeline::meeting::{Failure, TranscriptStatus};
    Some(match TranscriptStatus::parse(stored?)? {
        TranscriptStatus::Pending {
            retry_at_ms: Some(at),
        } if at > now_ms => (
            theme::icons::CLOCK,
            format!(
                "Transcription pending. Retrying at {}.",
                format::clock_time(at, now_ms, tz)
            ),
        ),
        TranscriptStatus::Pending { .. } => (
            theme::icons::CLOCK,
            "Transcription pending. Retrying shortly.".to_string(),
        ),
        TranscriptStatus::Failed(Failure::NoKey) => {
            (theme::icons::KEY, Failure::NoKey.message().to_string())
        }
        TranscriptStatus::Failed(failure) => {
            let mut message = failure.message().to_string();
            if let Some(label) = retry_label.filter(|_| failure.retryable()) {
                message.push_str(&format!(" Choose {label} to try again."));
            }
            (theme::icons::WARNING, message)
        }
    })
}

fn meta(detail: &MeetingDetail, tz: &TimeZone) -> String {
    let s = &detail.summary;
    let mut parts = vec![format::full_timestamp(s.started_ms, tz)];
    if let Some(end) = s.ended_ms {
        parts.push(format::duration(end - s.started_ms));
    }
    if let Some(app) = &s.app_hint {
        parts.push(hark_pipeline::meeting::app_display_name(app));
    }
    parts.push(if s.refined {
        "refined transcript".to_string()
    } else {
        format!("live transcript ({})", detail.stt_provider)
    });
    parts.join(" · ")
}

#[cfg(test)]
mod tests;
