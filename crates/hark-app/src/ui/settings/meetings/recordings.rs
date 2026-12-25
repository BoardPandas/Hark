//! Storage measurements, cap preview and confirmed deletion. Disk access
//! stays on the storage worker, including retries after a failed scan.
use crate::meeting::MeetingController;
use crate::storage::meetings::{BulkDeletion, Measurement, MeetingCmd};
use crate::storage::{StorageCmd, StorageHandle};
use crate::theme;
use crate::ui::widgets;
use egui::{RichText, Ui};
use hark_config::Settings;
use hark_meeting::plan_eviction;
use hark_meeting::storage::MB;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct Recordings {
    usage: Option<(u64, Measurement)>,
    measuring: Option<(u64, Receiver<Measurement>)>,
    confirm: Option<widgets::Confirm>,
    deleting: Option<Receiver<BulkDeletion>>,
    deletion_result: Option<BulkDeletion>,
}

const UNAVAILABLE: &str =
    "The storage worker is unavailable. Restart Hark to check your recordings.";

impl Recordings {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        draft: &mut Settings,
        saved: &Settings,
        meetings: &MeetingController,
        storage: Option<&StorageHandle>,
    ) {
        ui.label(RichText::new("Recordings").text_style(theme::subheading()));
        let Some(storage) = storage else {
            ui.label(RichText::new("The local database is unavailable.").weak());
            return;
        };
        self.poll();
        self.refresh_usage(storage);
        match &self.usage {
            Some((_, Ok(recordings))) => {
                let used = recordings.iter().map(|r| r.bytes).sum();
                ui.label(format!(
                    "{} of {} used by {} recordings",
                    gb(used),
                    gb(draft.meeting.audio_cap_bytes()),
                    recordings.len()
                ));
            }
            Some((_, Err(message))) => {
                widgets::inline_error(ui, message);
                if ui.button("Retry scan").clicked() {
                    self.usage = None;
                    self.refresh_usage(storage);
                }
            }
            None => {
                ui.label("Measuring recordings…");
            }
        }
        ui.horizontal(|ui| {
            ui.label("Keep up to");
            cap_editor(ui, &mut draft.meeting.audio_cap_mb);
        });
        ui.label(
            RichText::new(
                "Hark removes the oldest recordings first. Set 0 to remove audio after processing. \
                 Audio needed for a retry stays, along with transcripts and notes.",
            )
            .small()
            .weak(),
        );
        ui.checkbox(
            &mut draft.meeting.compress_audio,
            "Compress kept recordings (about 29 MB per hour)",
        );

        let recordings = self.usage.as_ref().and_then(|(_, r)| r.as_ref().ok());
        let cap = draft.meeting.audio_cap_bytes();
        if let Some(recordings) = recordings {
            let protected = meetings.protected_ids();
            let protected: Vec<&str> = protected.iter().map(String::as_str).collect();
            let plan = plan_eviction(recordings, cap, &protected);
            if draft.meeting.audio_cap_mb < saved.meeting.audio_cap_mb && !plan.evict.is_empty() {
                widgets::small_warning(ui, format!(
                    "Saving removes audio from your {} oldest eligible meeting{}. Transcripts stay.",
                    plan.evict.len(),
                    if plan.evict.len() == 1 { "" } else { "s" }
                ));
            }
            if plan.over_cap && cap > 0 {
                widgets::small_warning(
                    ui,
                    "Recordings in use or needed for a retry exceed this limit.",
                );
            }
        } else if draft.meeting.audio_cap_mb < saved.meeting.audio_cap_mb {
            widgets::small_warning(
                ui,
                "Saving may delete older recordings. The number affected is currently unavailable.",
            );
        }

        ui.add_space(theme::GAP);
        ui.horizontal(|ui| {
            if ui.button("Open folder").clicked() {
                crate::ui::meetings::open_meetings_folder();
            }
            let can_delete = self.deleting.is_none() && recordings.is_some_and(|r| !r.is_empty());
            if ui.add_enabled(can_delete, egui::Button::new("Delete all meeting audio")).clicked() {
                self.confirm = Some(widgets::Confirm::new(
                    "Delete all meeting audio?",
                    "This removes saved recordings from this device. Hark keeps transcripts, notes and any audio in use or needed for a retry.",
                    "Delete audio",
                ));
            }
        });
        if let Some(confirm) = &mut self.confirm {
            match confirm.show(ui, "meetings-delete-audio") {
                Some(true) => {
                    let (reply, done) = mpsc::channel();
                    self.deletion_result = None;
                    if storage
                        .sender()
                        .send(StorageCmd::Meeting(MeetingCmd::DeleteAllAudio {
                            protected: meetings.protected_ids(),
                            reply,
                        }))
                        .is_ok()
                    {
                        self.deleting = Some(done);
                    } else {
                        self.deletion_result = Some(Err(UNAVAILABLE));
                    }
                    self.confirm = None;
                }
                Some(false) => self.confirm = None,
                None => {}
            }
        }
        if self.deleting.is_some() {
            ui.label("Deleting meeting audio…");
        }
        match self.deletion_result {
            Some(Err(message)) => widgets::inline_error(ui, message),
            Some(Ok(true)) => {
                ui.label("Hark kept recordings in use or needed for a retry. Other meeting audio was removed.");
            }
            Some(Ok(false)) => {
                ui.label("Meeting audio removed. Transcripts and notes were kept.");
            }
            None => {}
        }
    }

    fn refresh_usage(&mut self, storage: &StorageHandle) {
        let generation = storage.generation();
        if self.measuring.is_some()
            || self.deleting.is_some()
            || self.usage.as_ref().is_some_and(|(g, _)| *g == generation)
        {
            return;
        }
        self.usage = None;
        let (reply, done) = mpsc::channel();
        if storage
            .sender()
            .send(StorageCmd::Meeting(MeetingCmd::MeasureAudio { reply }))
            .is_ok()
        {
            self.measuring = Some((generation, done));
        } else {
            self.usage = Some((generation, Err(UNAVAILABLE)));
        }
    }

    fn poll(&mut self) {
        if let Some((generation, reply)) = &self.measuring {
            let result = match reply.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err(UNAVAILABLE),
            };
            self.usage = Some((*generation, result));
            self.measuring = None;
        }
        if let Some(reply) = &self.deleting {
            self.deletion_result = Some(match reply.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    Err("Deletion could not be confirmed. Restart Hark and check the recordings.")
                }
            });
            self.deleting = None;
            // Even a failed removal can leave a partially deleted directory.
            self.usage = None;
        }
    }
}

fn cap_editor(ui: &mut Ui, cap_mb: &mut u32) -> egui::Response {
    let mut cap_gb = f64::from(*cap_mb) / 1024.0;
    let response = ui.add(
        egui::DragValue::new(&mut cap_gb)
            .range(0.0..=1024.0)
            .speed(0.25)
            .max_decimals(1)
            // Tab reparses the displayed number even without an edit.
            // Every MB / 1024 is exact in f64. Rounding 50 MB to 0.0 GB
            // here would turn a later Save into a request to discard audio.
            .custom_formatter(|value, _| value.to_string())
            .suffix(" GB"),
    );
    if response.changed() {
        *cap_mb = (cap_gb * 1024.0).round() as u32;
    }
    response
}

fn gb(bytes: u64) -> String {
    let gb = bytes as f64 / (1024.0 * MB as f64);
    if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{} MB", bytes / MB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabbing_through_the_cap_preserves_megabytes_without_editing() {
        for initial in [50, 0, 1, 51, 512, 1023, 1024, 1025, 1_048_575, 1_048_576] {
            let ctx = egui::Context::default();
            let mut cap_mb = initial;
            let mut frame = |tab: bool| {
                let mut input = egui::RawInput::default();
                if tab {
                    input.events.push(egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let mut focus = (false, false);
                ctx.run_ui(input, |ui| {
                    let cap = cap_editor(ui, &mut cap_mb);
                    let next = ui.button("Next");
                    focus = (cap.has_focus(), next.has_focus());
                })
                .textures_delta
                .clear();
                assert_eq!(cap_mb, initial, "Tab changed a {initial} MB recording cap");
                focus
            };
            frame(false);
            assert_eq!(frame(true), (true, false));
            assert_eq!(frame(true), (false, true));
            frame(false);
        }
    }

    #[test]
    fn sizes_read_naturally() {
        assert_eq!(gb(500 * MB), "500 MB");
        assert_eq!(gb(5 * 1024 * MB), "5.0 GB");
        assert_eq!(gb(20 * 1024 * MB), "20 GB");
    }

    #[test]
    fn failed_measurement_can_be_retried_without_a_database_write() {
        use crate::storage::insights_tests::{encrypted_worker, wait_for_worker};
        let (dir, storage) = encrypted_worker(egui::Context::default());
        let path = dir.path().join("meetings");
        std::fs::write(&path, b"not a directory").unwrap();
        let mut panel = Recordings::default();
        panel.refresh_usage(&storage);
        wait_for_worker(&storage.sender());
        panel.poll();
        assert!(matches!(panel.usage, Some((_, Err(_)))));
        std::fs::remove_file(path).unwrap();
        panel.usage = None;
        panel.refresh_usage(&storage);
        wait_for_worker(&storage.sender());
        panel.poll();
        assert_eq!(panel.usage, Some((storage.generation(), Ok(Vec::new()))));
    }

    #[test]
    fn a_disconnected_deletion_reply_is_unconfirmed_and_invalidates_usage() {
        let (tx, rx) = mpsc::channel();
        let mut panel = Recordings {
            usage: Some((1, Ok(Vec::new()))),
            deleting: Some(rx),
            ..Default::default()
        };
        panel.poll();
        assert!(panel.deleting.is_some());
        drop(tx);
        panel.poll();
        assert!(panel.deleting.is_none());
        assert!(panel.usage.is_none());
        assert!(matches!(panel.deletion_result, Some(Err(_))));
    }
}
