//! Sharing a meeting (plan §4.10): copy notes and transcript as Markdown or
//! plain text, save them to a file, save the audio as a small MP3 or a WAV
//! anyone can play, or show the audio in its folder.
//!
//! Two rules from the plan's gotchas: a native save dialog opened on the egui
//! thread freezes the event loop (the recording pill included), so dialogs and
//! file writes run on a worker thread that wakes the UI when done; and
//! "Copy" goes straight to the clipboard, never through the injection
//! stash/restore path, which would put the old clipboard back.

use crate::storage::meetings::roster_of;
use hark_meeting::export::{
    self, ExportAction, ExportLine, ExportMeeting, ExportNotes, ExportOptions,
};
use hark_meeting::SpeakerKey;
use hark_store::MeetingDetail;
use hark_voice::MeetingNotes;
use jiff::tz::TimeZone;
use std::sync::mpsc::{self, Receiver};

mod excerpt;
mod files;
#[cfg(windows)]
mod native;
mod word;
pub(crate) use files::write_private_file;
pub(in crate::ui) use files::{ask_path, open_meetings_folder};
use files::{meeting_dir, save_audio, save_text, show_in_folder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShareAction {
    CopyMarkdown,
    CopyText,
    SaveMarkdown,
    SaveText,
    SaveSrt,
    SaveVtt,
    SaveDocx,
    #[cfg(target_os = "macos")]
    MacShare,
    #[cfg(windows)]
    WindowsShare,
    SaveExcerpt,
    SaveMp3,
    SaveWav,
    ShowFolder,
}

/// The Share menu. Audio items only while the meeting still has audio.
pub(super) fn menu(ui: &mut egui::Ui, has_audio: bool) -> Option<ShareAction> {
    let mut picked = None;
    ui.menu_button("Share", |ui| {
        let mut item = |ui: &mut egui::Ui, label: &str, action: ShareAction| {
            if ui.button(label).clicked() {
                picked = Some(action);
                ui.close();
            }
        };
        item(ui, "Copy as Markdown", ShareAction::CopyMarkdown);
        item(ui, "Copy as text", ShareAction::CopyText);
        ui.separator();
        item(ui, "Save as Markdown…", ShareAction::SaveMarkdown);
        item(ui, "Save as text…", ShareAction::SaveText);
        item(ui, "Save subtitles as SRT…", ShareAction::SaveSrt);
        item(ui, "Save subtitles as VTT…", ShareAction::SaveVtt);
        item(ui, "Save as Word document…", ShareAction::SaveDocx);
        #[cfg(windows)]
        item(ui, "Share with Windows…", ShareAction::WindowsShare);
        #[cfg(target_os = "macos")]
        item(ui, "Share with macOS…", ShareAction::MacShare);
        if has_audio {
            ui.separator();
            item(ui, "Save an excerpt with audio…", ShareAction::SaveExcerpt);
            item(ui, "Save audio as MP3…", ShareAction::SaveMp3);
            item(ui, "Save audio as WAV…", ShareAction::SaveWav);
            item(ui, "Show audio in folder", ShareAction::ShowFolder);
        }
    });
    picked
}

/// The export model for one meeting, in the user's time zone.
pub(super) fn export_of(
    detail: &MeetingDetail,
    notes: Option<&MeetingNotes>,
    title: &str,
    tz: &TimeZone,
) -> ExportMeeting {
    let s = &detail.summary;
    let title = if title.trim().is_empty() {
        "Meeting".to_string()
    } else {
        title.trim().to_string()
    };
    let roster = roster_of(detail);
    let notes = notes.map(|n| n.render(&roster.notes_names()));
    ExportMeeting {
        title,
        started: crate::ui::format::full_timestamp(s.started_ms, tz),
        duration_ms: s.ended_ms.map_or_else(
            || {
                detail
                    .segments
                    .iter()
                    .map(|seg| seg.end_ms.max(0) as u64)
                    .max()
                    .unwrap_or(0)
            },
            |e| e.saturating_sub(s.started_ms).max(0) as u64,
        ),
        lines: detail
            .segments
            .iter()
            .map(|seg| {
                let key = SpeakerKey::effective(
                    seg.channel,
                    seg.speaker,
                    seg.speaker_override.as_deref(),
                );
                ExportLine {
                    at_ms: seg.start_ms.max(0) as u64,
                    end_ms: seg.end_ms.max(seg.start_ms).max(0) as u64,
                    speaker: roster.label(key),
                    slot: roster.slot(key),
                    text: seg.text.clone(),
                }
            })
            .collect(),
        notes: notes.as_ref().map(|n| ExportNotes {
            summary: n.summary.clone(),
            key_points: n.key_points.clone(),
            decisions: n.decisions.clone(),
            action_items: n
                .action_items
                .iter()
                .map(|a| ExportAction {
                    text: a.text.clone(),
                    owner: a.owner.clone(),
                    done: a.done,
                })
                .collect(),
        }),
    }
}

/// The outcome of the last share action, and any still running.
#[derive(Default)]
pub(super) struct Sharing {
    rx: Option<(String, Receiver<String>)>,
    status: Option<String>,
    excerpt: Option<excerpt::ExcerptDialog>,
    #[cfg(windows)]
    native: Option<native::WindowsShare>,
}

impl Sharing {
    pub(super) fn is_running(&self) -> bool {
        self.rx.is_some()
    }

    pub(super) fn editing_excerpt(&self) -> bool {
        self.excerpt.is_some()
    }

    /// A save already requested can finish, but the next meeting must never
    /// show the previous meeting's excerpt, share source or saved path.
    pub fn reset(&mut self) {
        self.status = None;
        self.excerpt = None;
        #[cfg(windows)]
        {
            self.native = None;
        }
    }

    pub fn poll(&mut self, selected: Option<&str>) {
        let Some((owner, rx)) = &self.rx else {
            return;
        };
        let status = match rx.try_recv() {
            Ok(status) => status,
            Err(mpsc::TryRecvError::Disconnected) => {
                "The save worker stopped before completing.".into()
            }
            Err(mpsc::TryRecvError::Empty) => return,
        };
        self.status = (selected == Some(owner.as_str())).then_some(status);
        self.rx = None;
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        audio_key: Option<hark_crypto::AudioKey>,
    ) {
        if self.rx.is_some() {
            return;
        }
        let Some(mut dialog) = self.excerpt.take() else {
            return;
        };
        match dialog.show(ctx, id) {
            excerpt::DialogAction::Keep => self.excerpt = Some(dialog),
            excerpt::DialogAction::Cancel => {}
            excerpt::DialogAction::Save => {
                self.spawn(ctx, id, move || dialog.save(audio_key.as_ref()))
            }
        }
    }

    pub fn run(
        &mut self,
        ctx: &egui::Context,
        action: ShareAction,
        id: &str,
        export: ExportMeeting,
        audio_key: Option<hark_crypto::AudioKey>,
    ) {
        if self.rx.is_some() {
            self.status = Some("Finish the current save before starting another.".to_string());
            return;
        }
        let opts = ExportOptions::default();
        match action {
            ShareAction::CopyMarkdown => {
                ctx.copy_text(export::to_markdown(&export, opts));
                self.status = Some("Copied as Markdown.".to_string());
            }
            ShareAction::CopyText => {
                ctx.copy_text(export::to_text(&export, opts));
                self.status = Some("Copied as text.".to_string());
            }
            ShareAction::SaveMarkdown => {
                let name = export::safe_file_name(&export.title, "md");
                let body = export::to_markdown(&export, opts);
                self.spawn(ctx, id, move || save_text(name, body, "Markdown", "md"));
            }
            ShareAction::SaveText => {
                let name = export::safe_file_name(&export.title, "txt");
                let body = export::to_text(&export, opts);
                self.spawn(ctx, id, move || save_text(name, body, "Text", "txt"));
            }
            ShareAction::SaveSrt | ShareAction::SaveVtt => {
                let vtt = action == ShareAction::SaveVtt;
                let (filter, ext) = if vtt {
                    ("WebVTT subtitles", "vtt")
                } else {
                    ("SubRip subtitles", "srt")
                };
                let name = export::safe_file_name(&export.title, ext);
                let body = if vtt {
                    export::to_vtt(&export)
                } else {
                    export::to_srt(&export)
                };
                self.spawn(ctx, id, move || save_text(name, body, filter, ext));
            }
            ShareAction::SaveDocx => self.spawn(ctx, id, move || word::save(export)),
            #[cfg(windows)]
            ShareAction::WindowsShare => {
                self.native = None;
                match native::WindowsShare::show(&export.title, &export::to_text(&export, opts)) {
                    Ok(native) => {
                        self.native = Some(native);
                        self.status = Some("Choose an app in Windows Share.".into());
                    }
                    Err(error) => {
                        self.status = Some(format!("Could not open Windows Share: {error}"))
                    }
                }
            }
            #[cfg(target_os = "macos")]
            ShareAction::MacShare => {
                self.status = Some(
                    match crate::macos::share_text(&export::to_text(&export, opts)) {
                        Ok(()) => "Choose an app in the share sheet.".into(),
                        Err(error) => error.into(),
                    },
                );
            }
            ShareAction::SaveExcerpt => {
                self.excerpt = Some(excerpt::ExcerptDialog::new(id, export))
            }
            ShareAction::SaveMp3 | ShareAction::SaveWav => {
                let dir = meeting_dir(id);
                let mp3 = action == ShareAction::SaveMp3;
                let name = export::safe_file_name(&export.title, if mp3 { "mp3" } else { "wav" });
                self.spawn(ctx, id, move || {
                    save_audio(dir, name, mp3, audio_key.as_ref())
                });
            }
            ShareAction::ShowFolder => {
                let dir = meeting_dir(id);
                self.spawn(ctx, id, move || show_in_folder(dir));
            }
        }
    }

    fn spawn(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        job: impl FnOnce() -> String + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.status = Some("Working…".to_string());
        self.rx = Some((id.to_owned(), rx));
        let spawned = std::thread::Builder::new()
            .name("hark-meeting-share".to_string())
            .spawn(move || {
                let _ = tx.send(job());
                crate::app::wake_ui(&ctx);
            });
        if let Err(e) = spawned {
            self.rx = None;
            self.status = Some(format!("Could not start saving: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hark_store::{NameSource, SpeakerName};

    #[test]
    fn leaving_a_meeting_discards_its_excerpt_and_late_save_result() {
        let ctx = egui::Context::default();
        let detail = super::super::transcript::tests::detail();
        let export = export_of(&detail, None, "First", &TimeZone::UTC);
        let mut sharing = Sharing::default();
        sharing.run(&ctx, ShareAction::SaveExcerpt, "m", export, None);
        assert!(sharing.excerpt.is_some());
        sharing.show(&ctx, "other", None);
        assert!(sharing.excerpt.is_none());
        let export = export_of(&detail, None, "First", &TimeZone::UTC);
        sharing.run(&ctx, ShareAction::SaveExcerpt, "m", export, None);
        sharing.reset();
        assert!(sharing.excerpt.is_none());

        let (reply, rx) = mpsc::channel();
        sharing.rx = Some(("m".into(), rx));
        sharing.reset();
        assert!(sharing.rx.is_some(), "a pending save still owns its dialog");
        reply.send("Saved to first.txt.".into()).unwrap();
        sharing.poll(Some("other"));
        assert!(sharing.status().is_none());
        assert!(sharing.rx.is_none());
    }

    #[test]
    fn a_closed_meeting_editor_cannot_leave_restart_blocked() {
        let mut page = super::super::MeetingsPage::new();
        let detail = super::super::transcript::tests::detail();
        let export = export_of(&detail, None, "First", &TimeZone::UTC);
        page.selected = Some("m".into());
        page.detail.sharing.run(
            &egui::Context::default(),
            ShareAction::SaveExcerpt,
            "m",
            export,
            None,
        );
        assert!(page.restart_blocker().is_some());
        page.selected = None;
        assert!(page.restart_blocker().is_none());
    }

    #[test]
    fn a_detached_export_blocks_restart_until_the_app_polls_completion() {
        let mut page = super::super::MeetingsPage::new();
        let (release, wait) = mpsc::channel();
        page.detail
            .sharing
            .spawn(&egui::Context::default(), "m", move || {
                wait.recv().unwrap();
                "Saved".into()
            });
        page.detail.sharing.reset();
        assert!(
            page.restart_blocker().is_some(),
            "even with no selected meeting"
        );
        page.selected = Some("other".into());
        page.poll_exports();
        assert!(page.restart_blocker().is_some());

        release.send(()).unwrap();
        crate::storage::search_tests::wait_for(|| {
            page.poll_exports();
            page.restart_blocker().is_none().then_some(())
        });
        assert!(page.detail.sharing.status().is_none());

        let (tx, rx) = mpsc::channel();
        page.detail.sharing.rx = Some(("other".into(), rx));
        drop(tx);
        page.poll_exports();
        assert!(
            page.restart_blocker().is_none(),
            "a stopped worker cannot block forever"
        );
        assert!(page.detail.sharing.status().unwrap().contains("stopped"));
    }

    #[test]
    fn a_share_worker_runs_off_the_ui_thread_and_reports_to_its_meeting() {
        let mut sharing = Sharing::default();
        let ui = std::thread::current().id();
        sharing.spawn(&egui::Context::default(), "m", move || {
            assert_ne!(std::thread::current().id(), ui);
            "Done".into()
        });
        crate::storage::search_tests::wait_for(|| {
            sharing.poll(Some("m"));
            sharing.rx.is_none().then_some(())
        });
        assert_eq!(sharing.status(), Some("Done"));
    }

    fn named(key: &str, name: &str) -> SpeakerName {
        SpeakerName {
            key: key.into(),
            display_name: name.into(),
            source: NameSource::User,
            evidence_ms: None,
        }
    }

    /// The fixture's third line was transcribed as Speaker 2 (named Dana) and
    /// moved to Me (named Chaz): every format must say Chaz, none Dana.
    #[test]
    fn a_moved_line_and_a_renamed_me_reach_every_export() {
        let mut detail = super::super::transcript::tests::detail();
        detail.speakers = vec![named("me", "Chaz"), named("them:1", "Dana")];
        let tz = TimeZone::UTC;
        let meeting = export_of(&detail, None, "Sync", &tz);
        let speakers: Vec<&str> = meeting.lines.iter().map(|l| l.speaker.as_str()).collect();
        assert_eq!(speakers, ["Chaz", "Speaker 1", "Chaz", "Speaker 3"]);
        let slots: Vec<usize> = meeting.lines.iter().map(|l| l.slot).collect();
        assert_eq!(slots, [0, 1, 0, 3]);

        let opts = ExportOptions::default();
        let markdown = export::to_markdown(&meeting, opts);
        assert!(markdown.contains("**[00:02] Chaz:** line 2"), "{markdown}");
        let text = export::to_text(&meeting, opts);
        assert!(text.contains("[00:02] Chaz: line 2"), "{text}");
        let srt = export::to_srt(&meeting);
        assert!(srt.contains("Chaz: line 2"), "{srt}");
        let word = word::document(&meeting);
        assert!(word.contains(">Chaz<") && word.contains("line 2"), "{word}");
        let excerpt = export::excerpt(&meeting, 2_000, 2_500).unwrap();
        assert_eq!(excerpt.lines.len(), 1);
        assert_eq!(
            (excerpt.lines[0].speaker.as_str(), excerpt.lines[0].slot),
            ("Chaz", 0)
        );
        for output in [&markdown, &text, &srt, &word] {
            assert!(!output.contains("Dana"), "{output}");
            assert!(!output.contains("Speaker 2"), "{output}");
        }
    }

    #[test]
    fn exported_notes_carry_names_not_tokens() {
        let mut detail = super::super::transcript::tests::detail();
        detail.speakers = vec![named("me", "Chaz")];
        let notes = hark_voice::parse_notes(
            r#"{"title":"t","summary":"{Me} led.","action_items":[{"text":"Ship","owner":"{Speaker 1}"}]}"#,
            &[
                ("Me".to_string(), "me".to_string()),
                ("Speaker 1".to_string(), "them:0".to_string()),
            ],
        )
        .unwrap();
        let meeting = export_of(&detail, Some(&notes), "Sync", &TimeZone::UTC);
        let markdown = export::to_markdown(&meeting, ExportOptions::default());
        assert!(markdown.contains("Chaz led."), "{markdown}");
        assert!(markdown.contains("Ship (Speaker 1)"), "{markdown}");
        assert!(!markdown.contains("{{"), "{markdown}");
    }
}
