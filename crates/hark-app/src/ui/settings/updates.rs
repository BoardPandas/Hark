//! The Settings "Updates" section: the running version, a manual "Check for
//! updates" button with a live result, the install/restart controls, and the
//! auto-check-on-startup toggle. It reads and drives the shared [`Updater`]
//! (the same instance the startup banner uses); the toggle persists through the
//! settings draft on Save.

use crate::theme;
use crate::update::{Phase, Updater, CURRENT_VERSION};
use egui::{RichText, Ui};
use hark_config::Settings;

pub fn section(ui: &mut Ui, updater: &mut Updater, draft: &mut Settings) {
    ui.add_space(8.0);
    ui.label(RichText::new("Updates").text_style(theme::subheading()));
    ui.label(
        RichText::new(format!("You're on Hark v{CURRENT_VERSION}"))
            .small()
            .weak(),
    );

    let busy = updater.is_busy();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!busy, egui::Button::new("Check for updates"))
            .clicked()
        {
            updater.start_check(ui.ctx());
        }
        if matches!(updater.phase(), Phase::Checking) {
            ui.add(egui::Spinner::new().size(16.0));
            ui.label(RichText::new("Checking GitHub\u{2026}").small().weak());
        }
    });

    result(ui, updater);

    ui.add_space(6.0);
    ui.checkbox(
        &mut draft.updates.check_on_startup,
        "Check for updates automatically at startup",
    );

    ui.add_space(theme::GAP);
    ui.label(
        RichText::new(
            "Meeting audio is compressed with LAME (LGPL). See THIRD_PARTY_NOTICES.md in Hark's install folder.",
        )
        .small()
        .weak(),
    );
}

fn result(ui: &mut Ui, updater: &mut Updater) {
    match updater.phase() {
        Phase::Idle | Phase::Checking => {}
        Phase::UpToDate => status(
            ui,
            theme::icons::CHECK,
            theme::success(ui.visuals()),
            "You're on the latest version.",
        ),
        Phase::Failed(msg) => super::form::error_row(ui, msg),
        Phase::Installing(release) => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0));
                ui.label(format!(
                    "Downloading and verifying Hark {}\u{2026}",
                    release.version
                ));
            });
        }
        Phase::Restarting(release) => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0));
                ui.label(format!("Preparing Hark {} for restart…", release.version));
            });
        }
        Phase::Available(release) => {
            status(
                ui,
                theme::icons::CIRCLE_NOTCH,
                theme::accent(ui.visuals()),
                &format!("Hark {} is available.", release.version),
            );
            notes_view(ui, &release.notes);
            if updater.can_self_install() {
                if ui.add(accent_button(ui, "Download & install")).clicked() {
                    updater.start_install(ui.ctx());
                }
            } else {
                // A bare "View release" is a dead end on Linux: the user is
                // looking at a page of .deb/.rpm/.pkg.tar.zst files with no
                // hint that their package manager is the thing that installs
                // them. Hark must not run that upgrade itself -- the files
                // belong to dpkg/rpm/pacman (see hark-update's module docs).
                #[cfg(target_os = "linux")]
                ui.label("Install it with your package manager, or download it below.");
                #[cfg(target_os = "macos")]
                ui.label("Self-updates require a signed Hark app installed in a writable Applications folder. Development builds can download releases below.");
                if ui.button("View release").clicked() {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab(release.html_url.clone()));
                }
            }
        }
        Phase::Ready { release, .. } => {
            status(
                ui,
                theme::icons::CHECK,
                theme::success(ui.visuals()),
                &format!("Hark {} downloaded and verified.", release.version),
            );
            notes_view(ui, &release.notes);
            if let Some(reason) = updater.restart_blocker {
                ui.label(reason);
            } else if ui.add(accent_button(ui, "Restart to finish")).clicked() {
                updater.restart(ui.ctx());
            }
        }
    }
}

fn status(ui: &mut Ui, icon: &str, color: egui::Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.label(theme::icon_text(icon).color(color));
        ui.label(text);
    });
}

fn accent_button(ui: &Ui, text: &str) -> theme::ActionButton {
    theme::primary_button(ui.visuals(), text)
}

/// Release notes as plain text in a bounded scroller (GitHub bodies are
/// Markdown; egui has no Markdown renderer, so they show verbatim).
fn notes_view(ui: &mut Ui, notes: &str) {
    let notes = notes.trim();
    if notes.is_empty() {
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("update-notes")
        .max_height(140.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.label(RichText::new(notes).small());
        });
}
