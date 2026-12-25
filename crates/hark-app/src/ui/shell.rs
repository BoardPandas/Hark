//! Native window shell: responsive sidebar, appearance picker, update banner,
//! persistent pipeline status, and the existing page editors.

use crate::meeting::MeetingController;
use crate::pipeline::PipelineController;
use crate::storage::StorageHandle;
use crate::theme;
use crate::ui::{footer, navigation, pages};
use crate::update::{Phase, Updater};
use hark_config::Settings;

use egui::{Frame, Margin, Panel, RichText, Sides, Stroke, Ui};

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    page: &mut pages::Page,
    settings: &mut Settings,
    pipeline: &mut PipelineController,
    meetings: &mut MeetingController,
    views: &mut pages::Views,
    updater: &mut Updater,
    storage: Option<&StorageHandle>,
    storage_error: Option<&str>,
) {
    // The footer claims the full window width first; it is the always-
    // visible truth about the pipeline.
    let status = pipeline.status().clone();
    let intercepted = pipeline.shortcut_warning().map(str::to_owned);
    if let Some(section) = footer::show(ui, &status, settings, intercepted.as_deref()) {
        *page = pages::Page::Settings;
        views.settings.open(section);
    }

    // Stacked directly above the footer, outside the settings scroll area:
    // a Save that scrolls away is a Save the user does not know they owe.
    if *page == pages::Page::Settings {
        views.settings.unsaved_bar(ui, settings, pipeline);
    }

    // Page navigation keeps the Settings draft and cancels shortcut capture on leave.
    let before = *page;
    navigation::show(ui, page);
    if before == pages::Page::Settings && *page != before {
        views.settings.leave(pipeline);
    }
    if updater.banner_visible() {
        banner(ui, updater, page, &mut views.settings);
    }

    let panel_fill = ui.visuals().window_fill;
    egui::CentralPanel::default()
        .frame(
            Frame::default()
                .fill(panel_fill)
                .inner_margin(theme::CONTENT_MARGIN),
        )
        .show(ui, |ui| {
            pages::show(
                ui,
                page,
                settings,
                pipeline,
                meetings,
                views,
                updater,
                storage,
                storage_error,
            )
        });
}

/// The update strip beneath the top bar shows a message, Details, the
/// current action, and a dismiss button. Pair each status icon with a label.
fn banner(
    ui: &mut Ui,
    updater: &mut Updater,
    page: &mut pages::Page,
    settings: &mut crate::ui::settings::SettingsPage,
) {
    Panel::top("update-banner")
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::default()
                .fill(theme::tint(ui.visuals()))
                .stroke(Stroke::new(1.0, theme::divider(ui.visuals())))
                .inner_margin(Margin::symmetric(20, 9)),
        )
        .show(ui, |ui| {
            let tint = theme::accent(ui.visuals());
            let (icon, text, color) = match updater.phase() {
                Phase::Installing(r) => (None, format!("Updating Hark to {}…", r.version), tint),
                Phase::Restarting(r) => (
                    None,
                    format!("Preparing Hark {} for restart…", r.version),
                    tint,
                ),
                Phase::Ready { release, .. } => (
                    Some(theme::icons::CHECK),
                    updater.restart_blocker.map_or_else(
                        || format!("Hark {} is ready to install", release.version),
                        str::to_owned,
                    ),
                    tint,
                ),
                Phase::Available(r) => (
                    Some(theme::icons::ARROW_UP),
                    format!("Hark {} is available.", r.version),
                    tint,
                ),
                Phase::Failed(error) => (
                    Some(theme::icons::WARNING),
                    format!("Update failed. {error}"),
                    theme::danger(ui.visuals()),
                ),
                _ => return,
            };
            // Reserve room for Details and Dismiss even on a long failure.
            Sides::new().shrink_left().show(
                ui,
                |ui| {
                    if let Some(icon) = icon {
                        ui.label(theme::icon_text(icon).color(color));
                    } else {
                        ui.add(egui::Spinner::new().size(15.0).color(color));
                    }
                    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
                },
                |ui| {
                    if ui
                        .add(
                            egui::Button::new(theme::icon_text(theme::icons::X).color(tint))
                                .frame(false),
                        )
                        .on_hover_text("Dismiss")
                        .clicked()
                    {
                        updater.dismiss_banner();
                    }
                    banner_action(ui, updater, page, settings);
                },
            );
        });
}

/// The banner's primary action, matched to the current phase.
fn banner_action(
    ui: &mut Ui,
    updater: &mut Updater,
    page: &mut pages::Page,
    settings: &mut crate::ui::settings::SettingsPage,
) {
    let visuals = ui.visuals().clone();
    match updater.phase() {
        Phase::Installing(_) | Phase::Restarting(_) => {}
        Phase::Ready { .. } => {
            if updater.restart_blocker.is_none()
                && ui
                    .add(theme::primary_button(&visuals, "Restart now"))
                    .clicked()
            {
                updater.restart(ui.ctx());
            }
        }
        _ => {
            if updater.can_self_install() {
                if ui.add(theme::primary_button(&visuals, "Install")).clicked() {
                    updater.start_install(ui.ctx());
                }
            } else if let Some(url) = updater.release().map(|r| r.html_url.clone()) {
                if ui
                    .add(theme::primary_button(&visuals, "View release"))
                    .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
            }
            // Details opens the full release notes or failure message.
            if ui
                .add(
                    egui::Button::new(RichText::new("Details").color(theme::accent(ui.visuals())))
                        .frame(false),
                )
                .clicked()
            {
                *page = pages::Page::Settings;
                settings.open(crate::ui::settings::Section::Updates);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_shapes(shape: &egui::Shape, visit: &mut impl FnMut(&egui::epaint::TextShape)) {
        match shape {
            egui::Shape::Text(text) => visit(text),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    text_shapes(shape, visit);
                }
            }
            _ => {}
        }
    }

    fn labels(mut draw: impl FnMut(&mut Ui)) -> Vec<String> {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        // Allow the initial sizing pass to finish before inspecting text.
        let mut output = ctx.run_ui(egui::RawInput::default(), &mut draw);
        output.textures_delta.clear();
        let mut output = ctx.run_ui(egui::RawInput::default(), draw);
        output.textures_delta.clear();
        let mut labels = Vec::new();
        for clipped in &output.shapes {
            text_shapes(&clipped.shape, &mut |text| {
                labels.push(text.galley.text().to_owned())
            });
        }
        labels
    }

    #[test]
    fn home_and_empty_history_use_the_platform_shortcut_label() {
        let settings = Settings::default();
        let chord = &settings.hotkey.ptt_key;
        let expected = hark_hotkey::pretty_chord(chord);
        let mut home = crate::ui::home::HomePage::new();
        let home_labels = labels(|ui| {
            let _ = home.show(
                ui,
                &settings,
                &crate::pipeline::PipelineStatus::Idle,
                None,
                None,
            );
        });
        assert!(home_labels.contains(&expected));

        let (_dir, storage) =
            crate::storage::insights_tests::encrypted_worker(egui::Context::default());
        let mut history = crate::ui::history::HistoryPage::new();
        let history_labels = labels(|ui| {
            let _ = history.show(ui, Some(&storage), None, chord, None);
        });
        assert!(history_labels.iter().any(|label| label.contains(&expected)));
    }

    #[test]
    fn keychain_read_errors_are_visible_in_the_footer_without_hover() {
        let status =
            crate::pipeline::PipelineStatus::key_failure(&hark_keychain::KeyError::Backend {
                account: "deepgram".into(),
                detail: "locked".into(),
            });
        let shown = labels(|ui| {
            let _ = footer::show(ui, &status, &Settings::default(), None);
        });
        assert!(shown
            .iter()
            .any(|label| label.contains("Can't read the STT key")));
        assert!(shown.iter().any(|label| label == "Open Settings"));
    }

    #[test]
    fn navigation_labels_fit_small_windows_in_all_themes() {
        // Every (appearance, lettering) pair: Wizard's larger Alegreya and its
        // Cinzel brand must fit the same windows Modern does.
        let pairs = theme::Appearance::ALL
            .into_iter()
            .flat_map(|appearance| theme::Lettering::ALL.map(|lettering| (appearance, lettering)));
        for preference in pairs {
            // One context per pair: loading the fonts is nearly all the cost.
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            theme::set_appearance(&ctx, preference.0);
            theme::set_lettering(&ctx, preference.1);
            for (width, height) in [
                (720.0, 480.0),
                (760.0, 480.0),
                (900.0, 480.0),
                (960.0, 640.0),
            ] {
                let mut page = pages::Page::Settings;
                for frame in 0..3 {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, height),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            // Reserve both the persistent status and dirty Settings bars.
                            Panel::bottom("test-footers")
                                .exact_size(90.0)
                                .show(ui, |_| {});
                            navigation::show(ui, &mut page);
                        },
                    );
                    output.textures_delta.clear();
                    // egui's first sizing pass may not paint all new widgets.
                    if frame == 0 {
                        continue;
                    }
                    let mut labels = Vec::new();
                    for clipped in &output.shapes {
                        text_shapes(&clipped.shape, &mut |text| {
                            let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                            assert!(
                                rect.left() >= 0.0 && rect.right() <= width,
                                "{preference:?} {width}x{height}: {:?} overflows: {rect:?}",
                                text.galley.text()
                            );
                            let is_page = pages::Page::ALL
                                .iter()
                                .any(|page| text.galley.text().contains(page.label()));
                            if is_page {
                                assert!(clipped.clip_rect.expand(1.0).contains_rect(rect),
                                    "{preference:?} {width}x{height}: {:?} clipped: {rect:?} by {:?}", text.galley.text(), clipped.clip_rect);
                            }
                            labels.push(text.galley.text().to_owned());
                        });
                    }
                    for page in [
                        "Home",
                        "History",
                        "Spellbook",
                        "Invocations",
                        "Insights",
                        "Settings",
                    ] {
                        assert!(
                            labels.iter().any(|label| label.contains(page)),
                            "{preference:?} {width}x{height}: missing {page}: {labels:?}"
                        );
                    }
                }
            }
        }
    }
}
