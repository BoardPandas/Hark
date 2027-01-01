//! Settings navigation and grouped surfaces. The draft belongs to SettingsPage,
//! so moving between sections never discards a field or re-seeds its buffer.

use super::{cleanup, form, hotkey, keys, preferences, stt_card, updates, SettingsPage};
use crate::meeting::MeetingController;
use crate::storage::StorageHandle;
use crate::{pipeline::PipelineController, theme, update::Updater};
use egui::{RichText, Ui};
use hark_config::Settings;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Section {
    #[default]
    General,
    Dictation,
    Audio,
    Meetings,
    Behavior,
    Privacy,
    Updates,
}

impl Section {
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Dictation,
        Self::Audio,
        Self::Meetings,
        Self::Behavior,
        Self::Privacy,
        Self::Updates,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Dictation => "Dictation",
            Self::Audio => "Audio & shortcut",
            Self::Meetings => "Meetings",
            Self::Behavior => "Behavior",
            Self::Privacy => "Privacy",
            Self::Updates => "Updates",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::General => theme::icons::GEAR,
            Self::Dictation => theme::icons::WAVEFORM,
            Self::Audio => theme::icons::MICROPHONE,
            Self::Meetings => theme::icons::CLOCK,
            Self::Behavior => theme::icons::GEAR,
            Self::Privacy => theme::icons::KEY,
            Self::Updates => theme::icons::ARROW_UP,
        }
    }

    /// A fixed hue per section for its nav icon. Seven sections share six
    /// hues, so General and Updates (the ends of the list) share Blue;
    /// Meetings wears the Meetings page's Teal.
    fn hue(self) -> theme::Hue {
        match self {
            Self::General | Self::Updates => theme::Hue::Blue,
            Self::Dictation => theme::Hue::Violet,
            Self::Audio => theme::Hue::Green,
            Self::Meetings => theme::Hue::Teal,
            Self::Behavior => theme::Hue::Gold,
            Self::Privacy => theme::Hue::Rose,
        }
    }
}

impl SettingsPage {
    pub fn open(&mut self, section: Section) {
        self.section = section;
        self.get_started.dismissed = true;
    }

    pub fn leave(&mut self, pipeline: &mut PipelineController) {
        self.hotkey.cancel(pipeline);
    }

    pub(super) fn navigation(&mut self, ui: &mut Ui) {
        for section in Section::ALL {
            if section == Section::Meetings && !hark_pipeline::meeting::meetings_supported() {
                continue;
            }
            let ink = theme::hue(ui.visuals(), section.hue());
            let label =
                theme::hued_icon_label_job(ui.style(), section.icon(), section.label(), ink);
            if theme::nav_button(ui, label, self.section == section).clicked() {
                self.section = section;
            }
        }
    }

    pub(super) fn section_body(
        &mut self,
        ui: &mut Ui,
        saved: &mut Settings,
        pipeline: &mut PipelineController,
        updater: &mut Updater,
        meetings: &MeetingController,
        storage: Option<&StorageHandle>,
    ) {
        // Check after navigation so a section click disarms the hook this frame.
        if self.section != Section::Audio {
            self.leave(pipeline);
        }
        egui::ScrollArea::vertical()
            .id_salt(("settings-section", self.section))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Shadows need a little room inside the scroller's clip rect.
                egui::Frame::new()
                    .inner_margin(theme::SHADOW_MARGIN)
                    .show(ui, |ui| match self.section {
                        Section::General => {
                            theme::card(ui, |ui| {
                                self.close_requested |=
                                    preferences::general_section(ui, &mut self.draft);
                                #[cfg(target_os = "macos")]
                                {
                                    ui.separator();
                                    ui.heading("Permissions");
                                    crate::macos::permission_controls(ui);
                                    if ui.button("Retry dictation after granting access").clicked()
                                    {
                                        pipeline.start(saved, ui.ctx());
                                    }
                                }
                            });
                        }
                        Section::Dictation => self.dictation_section(ui, saved, pipeline),
                        Section::Audio => self.audio_section(ui, pipeline),
                        Section::Meetings => {
                            if let Some(change) = self.meetings.show(
                                ui,
                                &mut self.draft,
                                saved,
                                &self.mic_devices,
                                meetings,
                                storage,
                            ) {
                                self.key_changed(change, ui, saved, pipeline);
                            }
                        }
                        Section::Behavior => {
                            theme::card(ui, |ui| {
                                preferences::behavior_section(ui, &mut self.draft)
                            });
                        }
                        Section::Privacy => {
                            theme::card(ui, |ui| preferences::privacy_section(ui, &mut self.draft));
                            ui.add_space(theme::SECTION_GAP);
                            theme::card(ui, |ui| self.recovery_key.show(ui, storage.is_some()));
                        }
                        Section::Updates => {
                            theme::card(ui, |ui| updates::section(ui, updater, &mut self.draft));
                        }
                    });
            });
    }

    pub(super) fn dictation_section(
        &mut self,
        ui: &mut Ui,
        saved: &mut Settings,
        pipeline: &mut PipelineController,
    ) {
        self.speech_to_text_card(ui, saved, pipeline);
        ui.add_space(theme::SECTION_GAP);
        let key_change = theme::card(ui, |ui| {
            form::voice_section(ui, &mut self.draft, &mut self.voice_secret_clicks);
            self.app_voices
                .show(ui, &mut self.draft.voice, self.voice_secret_clicks);
            ui.add_space(theme::GAP);
            cleanup::section(
                ui,
                saved,
                &mut self.draft,
                &mut self.bufs,
                &mut self.cleanup_keys,
                &mut self.stt_keys,
                &mut self.cleanup_test,
            )
        })
        .inner;
        if let Some(change) = key_change {
            self.key_changed(change, ui, saved, pipeline);
        }
        ui.add_space(theme::GAP);
        ui.label(
            RichText::new(stt_card::privacy_line(self.draft.local_stt.mode))
                .small()
                .weak(),
        );
    }

    /// All three editors can share an account. Refresh their cached status
    /// and invalidate affected probes before restarting any saved consumer.
    pub(super) fn key_changed(
        &mut self,
        change: keys::KeyChange,
        ui: &Ui,
        saved: &Settings,
        pipeline: &mut PipelineController,
    ) {
        self.stt_keys.apply_change(&change);
        if let Some(keys) = &mut self.cleanup_keys {
            keys.apply_change(&change);
        }
        self.meetings.key_changed(&change);
        let account = &change.account;
        self.test.key_changed(account);
        self.cleanup_test.key_changed(account);
        if change.affects_pipeline(saved) {
            pipeline.start(saved, ui.ctx());
        }
    }

    pub(super) fn audio_section(&mut self, ui: &mut Ui, pipeline: &mut PipelineController) {
        theme::card(ui, |ui| {
            if let Some(target) = hotkey::section(ui, &mut self.draft, &mut self.hotkey, pipeline) {
                self.hotkey.begin(target, ui.ctx(), pipeline);
            }
        });
        ui.add_space(theme::SECTION_GAP);
        theme::card(ui, |ui| {
            let level = pipeline.level_meter().map(|m| m.level());
            if form::mic_section(
                ui,
                &mut self.draft,
                &self.mic_devices,
                level,
                self.comms_default.as_deref(),
            ) {
                self.mic_devices = hark_audio::list_input_devices();
                self.comms_default = hark_audio::communications_default_device();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_settings_section_is_listed_once() {
        let listed: std::collections::HashSet<_> = Section::ALL.into_iter().collect();
        assert_eq!(listed.len(), Section::ALL.len());
    }
}
