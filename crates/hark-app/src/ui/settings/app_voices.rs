//! Voice per app: the rules under the default voice in Settings → Dictation.
//! An app is added by switching to it, so nobody has to know that Windows
//! calls the new Outlook "olk".

use super::form::{selectable_voices, subhead, voice_display};
use crate::theme;
use crate::ui::widgets::{caption, icon_button, small_warning};
use egui::{RichText, Ui};
use hark_config::{AppVoice, Voice};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

const PICK_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct AppVoices {
    picking: Option<Picking>,
    notice: Option<String>,
}

struct Picking {
    answer: Receiver<Option<String>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for Picking {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl AppVoices {
    pub(super) fn poll(&mut self, voice: &mut Voice) {
        let Some(picking) = &self.picking else { return };
        let answer = match picking.answer.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(answer) => answer,
            Err(TryRecvError::Disconnected) => None,
        };
        self.picking = None;
        self.notice = match answer {
            None => Some("Hark did not see you switch to another app. Try again.".into()),
            Some(app) if voice.apps.iter().any(|rule| rule.matches(&app)) => {
                Some(format!("{app} is already in the list."))
            }
            Some(app) => {
                voice.apps.push(AppVoice {
                    app,
                    voice: voice.default,
                });
                None
            }
        };
    }

    pub(super) fn show(&mut self, ui: &mut Ui, voice: &mut Voice, secret_clicks: u32) {
        ui.add_space(theme::GAP);
        subhead(ui, "Voice per app");
        caption(
            ui,
            "Use a different voice in the apps you choose, such as Casual in your chat app. \
             Every other app uses the voice above.",
        );
        self.rules(ui, voice, secret_clicks);
        if !hark_pipeline::can_see_apps() {
            small_warning(
                ui,
                "Wayland does not tell Hark which app you are in, so the voice above is used \
                 everywhere.",
            );
            return;
        }
        if self.picking.is_some() {
            let cancel = ui
                .horizontal_wrapped(|ui| {
                    ui.add(egui::Spinner::new().size(16.0));
                    ui.label("Switch to the app now and stay there for a second. Then come back.");
                    ui.button("Cancel").clicked()
                })
                .inner;
            if cancel {
                self.picking = None;
            }
        } else if ui.button("Add an app…").clicked() {
            self.start(ui.ctx());
        }
        if let Some(notice) = &self.notice {
            small_warning(ui, notice);
        }
    }

    fn rules(&self, ui: &mut Ui, voice: &mut Voice, secret_clicks: u32) {
        let mut remove = None;
        for (i, rule) in voice.apps.iter_mut().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&rule.app).strong());
                egui::ComboBox::from_id_salt(("app-voice", i))
                    .selected_text(voice_display(rule.voice))
                    .show_ui(ui, |ui| {
                        for name in selectable_voices(secret_clicks, rule.voice) {
                            ui.selectable_value(&mut rule.voice, name, voice_display(name));
                        }
                    });
                let label = format!("Remove {}", rule.app);
                if icon_button(ui, theme::icons::TRASH, &label).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            voice.apps.remove(i);
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        self.notice = None;
        let (tx, answer) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let (ctx, stop) = (ctx.clone(), cancelled.clone());
        let spawned = std::thread::Builder::new()
            .name("hark-pick-app".into())
            .spawn(move || {
                let _ = tx.send(hark_pipeline::next_app(PICK_TIMEOUT, &stop));
                crate::app::wake_ui(&ctx);
            });
        match spawned {
            Ok(_) => self.picking = Some(Picking { answer, cancelled }),
            Err(e) => self.notice = Some(format!("Hark could not look for apps: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hark_config::VoiceName;

    fn answered(app: Option<&str>, voice: &mut Voice) -> AppVoices {
        let (tx, answer) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut section = AppVoices {
            picking: Some(Picking { answer, cancelled }),
            notice: None,
        };
        section.poll(voice);
        assert!(section.picking.is_some(), "still waiting for the switch");
        tx.send(app.map(str::to_string)).unwrap();
        section.poll(voice);
        assert!(section.picking.is_none());
        section
    }

    #[test]
    fn a_picked_app_is_added_once_with_the_default_voice() {
        let mut voice = Voice::default();
        assert!(answered(Some("slack"), &mut voice).notice.is_none());
        assert_eq!(voice.apps.len(), 1);
        assert_eq!(voice.apps[0].voice, voice.default);
        let again = answered(Some("Slack"), &mut voice);
        assert!(again.notice.unwrap().contains("already in the list"));
        let none = answered(None, &mut voice);
        assert!(none.notice.unwrap().contains("Try again"));
        assert_eq!(voice.apps.len(), 1);
    }

    #[test]
    fn leaving_a_pick_tells_its_thread_to_stop() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let (_tx, answer) = mpsc::channel();
        drop(Picking {
            answer,
            cancelled: cancelled.clone(),
        });
        assert!(cancelled.load(Ordering::Relaxed));
    }

    #[test]
    fn every_rule_shows_its_app_and_voice() {
        let mut voice = Voice::default();
        voice.apps.push(AppVoice {
            app: "slack".into(),
            voice: VoiceName::Casual,
        });
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut frame = ctx.run_ui(Default::default(), |ui| {
            AppVoices::default().show(ui, &mut voice, 0)
        });
        frame.textures_delta.clear();
        let text: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        for wanted in ["slack", "Casual"] {
            assert!(text.iter().any(|t| t == wanted), "{wanted}: {text:?}");
        }
    }
}
