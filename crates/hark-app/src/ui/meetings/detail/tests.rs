use super::super::transcript::tests::detail;
use super::*;
use crate::storage::search_tests::Gated;

fn saved_recording() -> Gated {
    Gated::new(|store| {
        store
            .create_meeting(&hark_store::NewMeeting {
                id: "call".into(),
                started_ms: 0,
                app_hint: None,
                trigger: "manual".into(),
                stt_provider: "deepgram".into(),
            })
            .unwrap();
        store.finish_meeting("call", 1_000).unwrap();
        store.set_meeting_audio_bytes("call", 32_000).unwrap();
    })
}

#[test]
fn restart_waits_for_a_title_edit_until_the_rename_is_queued() {
    let gated = saved_recording();
    gated.write(StorageCmd::Meeting(MeetingCmd::Rename {
        id: "call".into(),
        title: "Original title".into(),
    }));
    let mut view = DetailView::default();
    let mut meetings = crate::meeting::MeetingController::new(None, None);
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut draw = |view: &mut DetailView, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                view.show(ui, &gated.handle, "call", &TimeZone::UTC, &mut meetings);
            },
        );
        output.textures_delta.clear();
        output.shapes
    };
    let pos = draw(&mut view, vec![])
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == "Original title" => {
                Some(t.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("meeting title");
    let click = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    draw(
        &mut view,
        vec![egui::Event::PointerMoved(pos), click(true), click(false)],
    );
    assert!(ctx.text_edit_focused());
    assert!(!view.has_unsaved_edits());
    draw(&mut view, vec![egui::Event::Text("Local edit".into())]);
    assert!(view.title.contains("Local edit"));
    assert!(view.has_unsaved_edits());
    draw(
        &mut view,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(!view.has_unsaved_edits());
    crate::storage::search_tests::wait_for(|| {
        let call = gated.handle.reader().meeting("call").unwrap().unwrap();
        (stored_title(&call) == view.title).then_some(())
    });
}

#[test]
fn generated_titles_reach_the_field_and_exports_but_keep_a_local_edit() {
    let gated = saved_recording();
    let mut clean = DetailView::default();
    let mut edited = DetailView::default();
    clean.refresh(&gated.handle, "call");
    edited.refresh(&gated.handle, "call");
    assert!(clean.title.is_empty());
    edited.title = "My draft".into();
    gated.write(StorageCmd::Meeting(MeetingCmd::Notes {
        id: "call".into(),
        notes_json: MeetingNotes::default().to_json(),
        title: "Generated title".into(),
    }));
    clean.refresh(&gated.handle, "call");
    edited.refresh(&gated.handle, "call");
    assert_eq!(edited.title, "My draft");
    let call = clean.detail.as_ref().unwrap();
    assert_eq!(
        clean.title,
        stored_title(call),
        "focus loss must not rename it"
    );
    let export = share::export_of(call, clean.notes.as_ref(), &clean.title, &TimeZone::UTC);
    assert_eq!(export.title, "Generated title");
}

fn request_transcription(view: &mut DetailView) {
    let call = view.detail.as_ref().unwrap();
    let pass = FinalPassAction::for_meeting(call);
    view.confirm_rerun = Some(
        widgets::Confirm::new(pass.title, pass.body, pass.label)
            .for_transcription(!call.segments.is_empty()),
    );
}

#[test]
fn a_scheduled_transcript_cancels_initial_upload_confirmation_on_the_same_meeting() {
    let mut gated = saved_recording();
    let mut view = DetailView::default();
    view.refresh(&gated.handle, "call");
    request_transcription(&mut view);
    assert!(!view.confirm_rerun.as_ref().unwrap().replaces_transcript());
    gated.write(StorageCmd::Meeting(MeetingCmd::Rename {
        id: "call".into(),
        title: "Renamed".into(),
    }));
    view.refresh(&gated.handle, "call");
    assert!(view.confirm_rerun.is_some(), "an unrelated write is safe");

    // A successful scheduled retry stores the transcript, then clears its status.
    gated
        .store
        .replace_meeting_segments(
            "call",
            &[hark_store::MeetingSegment {
                start_ms: 0,
                end_ms: 1_000,
                channel: 0,
                speaker: None,
                text: "transcript from the automatic retry".into(),
            }],
            true,
        )
        .unwrap();
    gated.write(StorageCmd::Meeting(MeetingCmd::TranscriptStatus {
        id: "call".into(),
        status: None,
    }));
    view.refresh(&gated.handle, "call");
    assert!(
        view.confirm_rerun.is_none(),
        "replacement needs new consent"
    );
    assert_eq!(
        FinalPassAction::for_meeting(view.detail.as_ref().unwrap()).label,
        "Re-run final pass"
    );
    request_transcription(&mut view);
    assert!(view.confirm_rerun.as_ref().unwrap().replaces_transcript());
}

#[test]
fn manual_save_failure_and_retry_schedule_are_both_visible() {
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let labels = |manual, stored| {
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let persisted = status_line(stored, 0, &TimeZone::UTC, None);
            show_pass_status(ui, Some(&manual), persisted);
        });
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let error = "The replacement transcript could not be saved.";
    let failed = labels(RerunStatus::Failed(error.into()), Some("pending:60000"));
    assert!(failed.iter().any(|line| line.contains(error)));
    assert!(failed.iter().any(|line| line.contains("Retrying at")));
    assert!(!failed
        .iter()
        .any(|line| line.contains("Final pass complete")));
    let complete = labels(RerunStatus::Complete, None);
    assert_eq!(
        complete,
        ["Final pass complete. The transcript has been updated."]
    );
}

#[test]
fn a_disabled_final_pass_cannot_keep_an_open_confirmation() {
    let gated = saved_recording();
    let mut view = DetailView::default();
    view.refresh(&gated.handle, "call");
    request_transcription(&mut view);
    let mut unavailable = crate::meeting::MeetingController::new(None, None);
    let ctx = egui::Context::default();
    theme::apply(&ctx);
    let mut output = ctx.run_ui(Default::default(), |ui| {
        view.show(ui, &gated.handle, "call", &TimeZone::UTC, &mut unavailable);
    });
    output.textures_delta.clear();
    assert!(view.confirm_rerun.is_none());
}

#[test]
fn switching_even_to_an_unreadable_meeting_resets_the_old_title_and_share_feedback() {
    let mut first = detail();
    first.summary.title = Some("First".into());
    let mut view = DetailView::default();
    view.load((1, "m".into()), Ok(Some(first)));
    let export = share::export_of(
        view.detail.as_ref().unwrap(),
        None,
        &view.title,
        &TimeZone::UTC,
    );
    view.sharing.run(
        &egui::Context::default(),
        share::ShareAction::CopyText,
        "m",
        export,
        None,
    );
    assert!(view.sharing.status().is_some());
    view.load(
        (1, "other".into()),
        Err(hark_store::StoreError::EncryptedWithoutKey),
    );
    assert!(view.title.is_empty());
    assert!(view.sharing.status().is_none());
    assert!(view.detail.is_none());
    let mut second = detail();
    second.summary.id = "other".into();
    second.summary.title = Some("Second".into());
    view.load((2, "other".into()), Ok(Some(second)));
    assert_eq!(view.title, "Second");
}

#[test]
fn deletion_reply_preserves_failure_and_only_marks_confirmed_success() {
    let (reply, receiver) = mpsc::channel();
    let mut view = DetailView {
        deleting: Some(("m1".to_string(), receiver)),
        ..DetailView::default()
    };
    view.poll();
    assert!(view.deleting.is_some());
    assert!(view.deleted.is_none());
    reply
        .send(Err("The recording is in use. Try Delete again.".to_string()))
        .unwrap();
    view.poll();
    assert!(view.deleting.is_none());
    assert!(view.deleted.is_none());
    assert_eq!(view.delete_error.as_ref().unwrap().0, "m1");
    assert!(view
        .delete_error
        .as_ref()
        .unwrap()
        .1
        .contains("Try Delete again"));
    let (reply, receiver) = mpsc::channel();
    view.deleting = Some(("m1".to_string(), receiver));
    reply.send(Ok(())).unwrap();
    view.poll();
    assert_eq!(view.deleted.as_deref(), Some("m1"));
}

#[test]
fn the_persisted_status_reads_as_a_sentence() {
    let tz = TimeZone::fixed(jiff::tz::offset(-5));
    let now = jiff::civil::date(2026, 10, 14)
        .at(16, 30, 0, 0)
        .to_zoned_datetime(tz.clone())
        .unwrap()
        .timestamp()
        .as_millisecond();
    let line = |s: &str| {
        status_line(Some(s), now, &tz, Some("Transcribe recording")).map(|(_, text)| text)
    };
    assert_eq!(
        line(&format!("pending:{}", now + 5 * 60_000)).as_deref(),
        Some("Transcription pending. Retrying at 4:35 PM.")
    );
    assert_eq!(
        line(&format!("pending:{}", now - 1)).as_deref(),
        Some("Transcription pending. Retrying shortly.")
    );
    assert_eq!(
        line("failed:silent").as_deref(),
        Some("This recording is silent; Hark captured no audio from either side.")
    );
    assert!(line("failed:no-key")
        .unwrap()
        .starts_with("No Deepgram key."));
    assert!(line("failed:network")
        .unwrap()
        .contains("Transcribe recording"));
    assert!(line("failed:auth").unwrap().contains("refused the key"));
    assert_eq!(line("failed:from-the-future"), None);
    assert_eq!(status_line(None, now, &tz, None), None);
}

#[test]
fn network_failure_points_only_to_the_available_button_without_guessing_attempts() {
    let mut call = detail();
    let line = |label| {
        status_line(Some("failed:network"), 0, &TimeZone::UTC, label)
            .unwrap()
            .1
    };
    assert_eq!(
        line(Some(FinalPassAction::for_meeting(&call).label)),
        "Deepgram could not be reached. Choose Re-run final pass to try again."
    );
    call.segments.clear();
    assert_eq!(
        line(Some(FinalPassAction::for_meeting(&call).label)),
        "Deepgram could not be reached. Choose Transcribe recording to try again."
    );
    assert_eq!(line(None), "Deepgram could not be reached.");
}

#[test]
fn disconnected_deletion_reply_never_claims_success() {
    let (reply, receiver) = mpsc::channel();
    let mut view = DetailView {
        deleting: Some(("m1".to_string(), receiver)),
        ..DetailView::default()
    };
    drop(reply);
    view.poll();
    assert!(view.deleted.is_none());
    assert!(view
        .delete_error
        .as_ref()
        .unwrap()
        .1
        .contains("could not be confirmed"));
}
