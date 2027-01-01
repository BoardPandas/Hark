//! General, dictation behavior, and history/privacy preferences.
use super::form::subhead;
use egui::{DragValue, RichText, Ui};
use hark_config::Settings;

/// Returns true for an explicit exit, independently of the draft preferences.
pub fn general_section(ui: &mut Ui, draft: &mut Settings) -> bool {
    subhead(ui, "General");
    ui.checkbox(&mut draft.startup.launch_at_login, "Launch Hark at startup");
    ui.label(
        RichText::new(if cfg!(target_os = "linux") {
            "Starts hidden in the system tray when your desktop session starts."
        } else {
            "Starts hidden in the system tray when you sign in."
        })
        .small()
        .weak(),
    );

    ui.add_space(crate::theme::GAP);
    ui.checkbox(&mut draft.general.always_on_top, "Always on top");
    ui.label(
        RichText::new(if cfg!(target_os = "linux") {
            "Keep the Hark window above other windows (unavailable on Wayland)."
        } else {
            "Keep the Hark window above other windows."
        })
        .small()
        .weak(),
    );

    ui.add_space(crate::theme::GAP);
    ui.checkbox(
        &mut draft.general.exit_on_close,
        "Exit when the window is closed",
    );
    ui.label(
        RichText::new("On: the X exits Hark. Off: the X hides Hark in the system tray.")
            .small()
            .weak(),
    );

    ui.add_space(crate::theme::SECTION_GAP);
    appearance_section(ui);

    ui.add_space(crate::theme::SECTION_GAP);
    ui.separator();
    ui.add_space(crate::theme::GAP);
    let close = ui.button("Close Program").clicked();
    ui.label(
        RichText::new("Fully exit Hark and stop dictation. Unsaved settings will be discarded.")
            .small()
            .weak(),
    );
    close
}

fn appearance_section(ui: &mut Ui) {
    subhead(ui, "Appearance");
    ui.horizontal(|ui| {
        ui.label("Theme");
        crate::theme::appearance_picker(ui);
    });
    crate::theme::lettering_toggle(ui);
    ui.label(
        RichText::new("Sets headings and text in a book face, in any theme. Parchment turns it on until you choose.")
            .small()
            .weak(),
    );
    ui.label(
        RichText::new("Applies immediately and is remembered on this device. System follows your desktop's light or dark appearance.")
            .small()
            .weak(),
    );
}

// egui clamps on first paint and again when Tab leaves the edit field.
// Keep valid TOML overrides in range even during keyboard navigation.
pub(super) fn count_editor(value: &mut u32, min: u32, max: u32) -> DragValue<'_> {
    let upper = max.max(*value);
    DragValue::new(value).range(min..=upper)
}

pub fn behavior_section(ui: &mut Ui, draft: &mut Settings) {
    ui.vertical(|ui| {
        subhead(ui, "Behavior");
        ui.horizontal(|ui| {
            ui.label("Skip cleanup below");
            ui.add(count_editor(&mut draft.voice.skip_below_words, 0, 50));
            ui.label("words");
        });
        ui.label(
            RichText::new("Short dictations stay verbatim; 0 sends everything to cleanup.")
                .small()
                .weak(),
        );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let ratio = &mut draft.voice.max_expansion_ratio;
            if *ratio == 0.0 {
                ui.label("Cleanup length limit is disabled.");
                if ui.button("Enable limit").clicked() {
                    *ratio = hark_config::Voice::default().max_expansion_ratio;
                }
                return;
            }
            let upper = (*ratio).max(5.0);
            ui.label("Reject cleanup longer than");
            ui.add(
                DragValue::new(ratio)
                    .range(1.0..=upper)
                    .speed(0.05)
                    .fixed_decimals(2)
                    .custom_formatter(|value, _| (value as f32).to_string()),
            );
            ui.label("x what you said");
        });
        ui.label(
            RichText::new(
                "Keeps a voice from turning a short remark into a paragraph: over the \
                     limit, your uncleaned words are injected instead.",
            )
            .small()
            .weak(),
        );

        ui.add_space(4.0);
        ui.checkbox(
            &mut draft.output.strip_single_word_period,
            "Drop the trailing period on single words",
        );
        ui.label(
            RichText::new(
                "When you dictate just one word, inject it without the trailing period a \
                     provider or cleanup voice adds.",
            )
            .small()
            .weak(),
        );
    });
}

pub fn privacy_section(ui: &mut Ui, draft: &mut Settings) {
    ui.vertical(|ui| {
        subhead(ui, "History & privacy");
        ui.checkbox(
            &mut draft.history.capture,
            "Save dictation history on this device",
        );
        ui.label(
            RichText::new(
                "Off: no transcript content is stored. Numeric Insights keep up to 366 days; \
                 lifetime totals continue. Clear history keeps these stats; Reset stats removes them.",
            )
            .small()
            .weak(),
        );
        ui.horizontal(|ui| {
            ui.label("Keep at most");
            ui.add(count_editor(&mut draft.history.max_entries, 1, 100_000));
            ui.label("entries, for");
            ui.add(count_editor(&mut draft.history.max_age_days, 1, 3_650));
            ui.label("days");
        });
        suggestions_row(ui, draft);
        ui.add_space(crate::theme::ROW_GAP);
        ui.checkbox(
            &mut draft.insights.track_apps,
            "Include app names in local Insights",
        );
        ui.label(RichText::new(
            "Only the app name when a dictation starts. No window or document titles, \
             no continuous tracking. Best effort on Windows, macOS and X11; unavailable on Wayland. \
             Turning this off stops future collection; Reset stats removes stored app counts."
        ).small().weak());
        ui.checkbox(
            &mut draft.insights.analyze_text,
            "Analyze retained history for words and phrases",
        );
        ui.label(RichText::new(
            "Opt-in analysis runs only on this device and uses retained transcripts. \
             Nothing is sent to a provider and no extra copy of the text is stored."
        ).small().weak());
        ui.add_space(6.0);
        ui.label(
            RichText::new(
                "Cloud transcription sends audio to your chosen provider; primary on-device \
                     transcription keeps audio here. Non-Verbatim cleanup sends text to your \
                     cleanup provider. Stats stay here, and so does dictation history unless you \
                     turn on suggestions above. Spellbook terms may be sent to your provider as \
                     accuracy hints.",
            )
            .small()
            .weak(),
        );
    });
}

/// The one choice that lets stored history leave this device, so it says so and
/// names where it goes.
fn suggestions_row(ui: &mut Ui, draft: &mut Settings) {
    ui.add_space(crate::theme::ROW_GAP);
    ui.add_enabled(
        draft.history.capture,
        egui::Checkbox::new(
            &mut draft.history.suggest_terms,
            "Suggest Spellbook terms from my dictation history",
        ),
    )
    .on_disabled_hover_text("Needs saved dictation history.");
    let provider = match hark_config::resolve_cleanup_provider(
        &draft.provider,
        &draft.voice,
        hark_config::VoiceName::Notes,
    ) {
        hark_config::CleanupResolution::Resolved(p) => {
            crate::theme::provider_chip(p.kind.label()).map(|(_, name)| name)
        }
        _ => None,
    };
    ui.label(
        RichText::new(format!(
            "Sends up to {} recent dictations as text to {}, at most once a day or when you \
             press Check now, to find names and terms Hark got wrong. Saved dictations leave \
             this device only while this is on. Nothing joins your Spellbook until you add it.",
            crate::storage::suggestions::MAX_DICTATIONS,
            provider.unwrap_or("your cleanup provider"),
        ))
        .small()
        .weak(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewing_and_tabbing_through_preferences_preserves_valid_file_overrides() {
        for ratio in ["0.0", "7.2567"] {
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            let saved = Settings::from_toml(&format!(
                "[voice]\nmax_expansion_ratio = {ratio}\nskip_below_words = 100\n\
                 [history]\nmax_entries = 150000\nmax_age_days = 4000"
            ))
            .unwrap();
            let mut draft = saved.clone();
            for frame in 0..10 {
                let mut input = egui::RawInput::default();
                if frame > 0 {
                    input.events.push(egui::Event::Key {
                        key: egui::Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                ctx.run_ui(input, |ui| {
                    behavior_section(ui, &mut draft);
                    privacy_section(ui, &mut draft);
                })
                .textures_delta
                .clear();
                assert_eq!(draft, saved, "frame {frame}");
            }
        }
    }
}
