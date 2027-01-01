//! The key section (spec §3.6): masked paste straight to the OS keychain,
//! a status line from a cached `key_status`, and Remove behind a confirm.
//! A stored key is never displayed back, in full or in part; the paste
//! buffer is cleared the moment the key is handed to the keychain.

use crate::theme;
use crate::ui::widgets::Confirm;
use egui::{Color32, Key, RichText, TextEdit, Ui};
use hark_config::{
    CleanupKeySource, CleanupResolution, FinalPass, Provider, ProviderKind, Settings, VoiceName,
};
use hark_keychain::KeyStatus;

/// The status travels with the change so other editors can refresh without
/// re-reading the keychain or ever receiving the credential.
pub(super) struct KeyChange {
    pub account: String,
    status: KeyStatus,
    source: &'static str,
}

impl KeyChange {
    pub(super) fn affects_pipeline(&self, saved: &Settings) -> bool {
        same_account(&self.account, saved.provider.kind.label())
            || super::cleanup::uses_account(&saved.voice, &self.account)
            // Editing the selected text needs the provider with every voice
            // on Verbatim.
            || (saved.hotkey.effective_edit_key().is_some()
                && super::cleanup::names_account(&saved.voice, &self.account))
    }
}

pub(super) fn same_account(a: &str, b: &str) -> bool {
    a == b || (cfg!(windows) && a.eq_ignore_ascii_case(b))
}

fn speech_address(provider: &Provider) -> Option<String> {
    if provider.kind == ProviderKind::Gemini {
        super::cleanup::default_provider(ProviderKind::Gemini).resolved_base_url()
    } else {
        provider.resolved_base_url()
    }
}

/// Every address that can use this account, including meeting notes when
/// dictation is Verbatim. Use Gemini's chat default as the identity of its
/// built-in Google services. The Live socket never follows a chat override.
fn destinations(settings: &Settings, account: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut add = |url: Option<String>| {
        if let Some(url) = url {
            urls.push(url.trim().trim_end_matches('/').to_owned());
        }
    };
    let speech = &settings.provider;
    if same_account(speech.kind.label(), account) {
        add(speech_address(speech));
        if speech.kind == ProviderKind::Gemini && settings.voice.provider.is_none() {
            if let CleanupResolution::Resolved(chat) =
                hark_config::resolve_cleanup_provider(speech, &settings.voice, VoiceName::Notes)
            {
                add(Some(chat.base_url));
            }
        }
    }
    if let Some(p) = &settings.voice.provider {
        if same_account(
            p.key_account.as_deref().unwrap_or_else(|| p.kind.label()),
            account,
        ) {
            add(p.resolved_base_url());
        }
    }
    // The final-pass editor is also available while Meetings is disabled.
    let meeting = match settings.meeting.final_pass {
        FinalPass::Deepgram => Some(ProviderKind::Deepgram),
        FinalPass::Gemini => Some(ProviderKind::Gemini),
        FinalPass::None => None,
    };
    if let Some(kind) = meeting.filter(|kind| same_account(kind.label(), account)) {
        add(speech_address(&Provider {
            kind,
            ..Provider::default()
        }));
    }
    urls.sort_unstable();
    urls.dedup();
    urls
}

/// Keychain writes are immediate, while address edits take effect on Save.
/// Check by account across all editors, even if the saved key is missing.
#[derive(Debug, PartialEq, Eq)]
enum StorePolicy {
    Single,
    Shared,
    SaveFirst,
}

fn store_policy(saved: &Settings, draft: &Settings, account: &str) -> StorePolicy {
    let current = destinations(saved, account);
    let next = destinations(draft, account);
    if !current.is_empty() && current != next {
        StorePolicy::SaveFirst
    } else if next.len() > 1 {
        StorePolicy::Shared
    } else {
        StorePolicy::Single
    }
}

/// A probe would otherwise send the existing credential to the edited address.
pub(super) fn probe_needs_save(
    saved: &Settings,
    draft: &Settings,
    voice: VoiceName,
    speech: bool,
) -> bool {
    if saved.provider == draft.provider
        && saved.voice.provider == draft.voice.provider
        && saved.meeting.final_pass == draft.meeting.final_pass
    {
        return false;
    }
    let changed = |account: &str, url: &str| {
        let current = destinations(saved, account);
        let target = url.trim().trim_end_matches('/');
        !current.is_empty() && !current.iter().any(|saved| saved == target)
    };
    if speech
        && speech_address(&draft.provider)
            .is_some_and(|url| changed(draft.provider.kind.label(), &url))
    {
        return true;
    }
    match hark_config::resolve_cleanup_provider(&draft.provider, &draft.voice, voice) {
        CleanupResolution::Resolved(p) => match p.key_source {
            CleanupKeySource::ReuseSttKey => changed(p.kind.label(), &p.base_url),
            CleanupKeySource::Account(account) => changed(&account, &p.base_url),
        },
        _ => false,
    }
}

pub struct KeySection {
    /// Stable modal/widget salt ("stt" / "cleanup"), not the account.
    id_salt: &'static str,
    account: String,
    /// Cached: reading the OS keychain per frame is forbidden (crate rules).
    status: KeyStatus,
    paste: String,
    /// Outcome of the last store/remove; persists until the next action.
    notice: Option<Result<String, String>>,
    confirm: Option<Confirm>,
}

impl KeySection {
    pub fn new(id_salt: &'static str, account: &str) -> Self {
        Self::with_status(id_salt, account, hark_keychain::key_status(account))
    }

    pub(super) fn with_status(id_salt: &'static str, account: &str, status: KeyStatus) -> Self {
        KeySection {
            id_salt,
            account: account.to_string(),
            status,
            paste: String::new(),
            notice: None,
            confirm: None,
        }
    }

    /// Point the section at a (possibly different) keychain account.
    /// Re-reads status only on an actual change, never per frame.
    pub fn sync_account(&mut self, account: &str) {
        if self.account != account {
            self.account = account.to_string();
            self.status = hark_keychain::key_status(account);
            self.clear_editor();
        }
    }

    pub(super) fn clear_editor(&mut self) {
        self.paste.clear();
        self.notice = None;
        self.confirm = None;
    }

    fn paste_field(&mut self, ui: &mut Ui) -> egui::Response {
        let mut field = TextEdit::singleline(&mut self.paste)
            .password(true)
            .hint_text("Paste API key")
            .desired_width(280.0)
            .show(ui);
        // Password masking still lets egui keep the plaintext in undo
        // history and restore it after a provider or account change.
        field.state.clear_undoer();
        field.response.response
    }

    /// Re-read the cached status (call after saves or external changes).
    pub fn refresh(&mut self) {
        self.status = hark_keychain::key_status(&self.account);
    }

    pub fn stored(&self) -> bool {
        matches!(self.status, KeyStatus::Stored)
    }

    pub fn status(&self) -> &KeyStatus {
        &self.status
    }

    pub(super) fn apply_change(&mut self, change: &KeyChange) {
        if self.id_salt != change.source && same_account(&self.account, &change.account) {
            self.status = change.status.clone();
            self.clear_editor();
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        saved: &Settings,
        draft: &Settings,
    ) -> Option<KeyChange> {
        self.show_with_link(ui, saved, draft, None)
    }

    /// `link` is (text, url) for the provider's key page, drawn on the
    /// status row only until a key is stored (spec A3).
    pub(super) fn show_with_link(
        &mut self,
        ui: &mut Ui,
        saved: &Settings,
        draft: &Settings,
        link: Option<(&str, &str)>,
    ) -> Option<KeyChange> {
        let mut changed = false;
        if hark_keychain::is_storage_account(&self.account) {
            crate::ui::widgets::inline_error(ui, "This account is reserved for encrypted storage. Choose a different keychain account.");
            return None;
        }

        // Which provider this key is for, in its hue. On a row of its own: a
        // hue never shares a row with the status glyph below it.
        if let Some((hue, name)) = theme::provider_chip(&self.account) {
            theme::chip(ui, hue, None, name);
        }
        let (icon, color, text) = status_line(ui.visuals(), &self.status, &self.account);
        ui.horizontal_wrapped(|ui| {
            ui.label(theme::icon_text(icon).color(color));
            ui.label(text);
            if let Some((link_text, url)) = link.filter(|_| !self.stored()) {
                ui.label(RichText::new("·").weak());
                ui.hyperlink_to(link_text, url);
            }
        });

        let policy = store_policy(saved, draft, &self.account);
        if policy == StorePolicy::SaveFirst {
            self.paste.clear();
            crate::ui::widgets::inline_error(
                ui,
                if self.stored() {
                    "Saving will reuse this key at the new address. For a different key, use a separate cleanup account or remove the old key before saving."
                } else {
                    "Choose Save changes to apply the new address before storing or testing its key. You can also use a separate cleanup account."
                },
            );
        } else if policy == StorePolicy::Shared {
            crate::ui::widgets::inline_error(ui, "This key will go to multiple addresses. Use a separate cleanup account if they need different keys.");
        }
        ui.horizontal_wrapped(|ui| {
            if policy != StorePolicy::SaveFirst {
                let response = self.paste_field(ui);
                let shared = policy == StorePolicy::Shared;
                let entered =
                    !shared && response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let has_input = !self.paste.trim().is_empty();
                let store = ui
                    .add_enabled(
                        has_input,
                        egui::Button::new(if shared { "Store for all" } else { "Store" }),
                    )
                    .clicked();
                if (store || entered) && has_input {
                    match hark_keychain::store_key(&self.account, &self.paste) {
                        Ok(()) => {
                            self.notice = Some(Ok("Key stored".to_string()));
                            changed = true;
                        }
                        Err(e) => self.notice = Some(Err(e.to_string())),
                    }
                    // The paste buffer never outlives the store attempt.
                    self.paste.clear();
                    self.refresh();
                }
            }
            if self.stored() && ui.button("Remove").clicked() {
                self.confirm = Some(Confirm::new(
                    "Remove key?",
                    format!(
                        "Hark forgets the \"{}\" key stored in the OS keychain. \
                         All features using this key will lose access.",
                        self.account
                    ),
                    "Remove key",
                ));
            }
        });

        if let Some(notice) = &self.notice {
            let (icon, color, text) = match notice {
                Ok(t) => (
                    theme::icons::CHECK,
                    theme::success(ui.visuals()),
                    t.as_str(),
                ),
                Err(t) => (
                    theme::icons::WARNING,
                    theme::danger(ui.visuals()),
                    t.as_str(),
                ),
            };
            ui.horizontal(|ui| {
                ui.label(theme::icon_text(icon).color(color));
                ui.label(RichText::new(text).small());
            });
        }

        if let Some(confirm) = &mut self.confirm {
            match confirm.show(ui, self.id_salt) {
                Some(true) => {
                    match hark_keychain::delete_key(&self.account) {
                        Ok(()) => {
                            self.paste.clear();
                            self.notice = Some(Ok("Key removed".to_string()));
                            changed = true;
                        }
                        Err(e) => self.notice = Some(Err(e.to_string())),
                    }
                    self.refresh();
                    self.confirm = None;
                }
                Some(false) => self.confirm = None,
                None => {}
            }
        }
        changed.then(|| KeyChange {
            account: self.account.clone(),
            status: self.status.clone(),
            source: self.id_salt,
        })
    }
}

/// Pure status -> (icon, color, copy) mapping (the testable seam). Status is
/// never conveyed by color alone; the icon and copy carry it too.
fn status_line(
    visuals: &egui::Visuals,
    status: &KeyStatus,
    account: &str,
) -> (&'static str, Color32, String) {
    match status {
        KeyStatus::Stored => (
            theme::icons::CHECK,
            theme::success(visuals),
            format!("Key stored for {account}"),
        ),
        KeyStatus::Missing => (
            theme::icons::KEY,
            theme::warning(visuals),
            format!("No key for {account} yet"),
        ),
        KeyStatus::Backend(detail) => (
            theme::icons::WARNING,
            theme::danger(visuals),
            format!("Keychain unavailable: {detail}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cleared_key_cannot_be_restored_by_undo_in_the_next_editor() {
        let ctx = egui::Context::default();
        let mut key = KeySection::with_status("cleanup", "old-account", KeyStatus::Missing);
        key.paste = "synthetic value".into();
        // The first frame requests focus. On the second, egui records undo history.
        for _ in 0..2 {
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                key.paste_field(ui).request_focus();
            });
            frame.textures_delta.clear();
        }
        let id = ctx.memory(|m| m.focused()).expect("focused key field");
        key.clear_editor();
        let undo = TextEdit::load_state(&ctx, id).unwrap().undoer();
        assert!(!undo.has_undo(&(Default::default(), key.paste)));
    }

    #[test]
    fn a_cleanup_gateway_change_blocks_every_editor_for_its_account() {
        let saved = Settings::from_toml(
            "[provider]\nkind='gemini'\n[meeting]\nfinal_pass='gemini'\n\
             [voice.provider]\nkind='openai-compatible'\nkey_account='gemini'\nbase_url='https://a.example/v1'",
        )
        .unwrap();
        let mut draft = saved.clone();
        draft.voice.provider.as_mut().unwrap().base_url = Some("https://b.example/v1".into());
        assert!(probe_needs_save(&saved, &draft, VoiceName::Clean, true));
        assert!(probe_needs_save(&saved, &draft, VoiceName::Clean, false));
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        for source in ["stt", "cleanup", "meetings-gemini"] {
            let mut key = KeySection::with_status(source, "gemini", KeyStatus::Stored);
            key.paste = "new value".into();
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                assert!(key.show(ui, &saved, &draft).is_none());
            });
            frame.textures_delta.clear();
            let labels: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                })
                .collect();
            assert!(key.paste.is_empty());
            assert!(!labels.iter().any(|s| s.starts_with("Store")));
            assert!(labels.contains(&"Remove"));
        }
        assert_eq!(store_policy(&draft, &draft, "gemini"), StorePolicy::Shared);
    }

    #[test]
    fn first_setup_and_safe_edits_allow_key_storage() {
        let saved = Settings::default();
        let mut draft = Settings::from_toml(
            "[provider]\nkind='openai-compatible'\nbase_url='https://gateway.example/v1'",
        )
        .unwrap();
        let account = draft.provider.kind.label();
        assert_eq!(store_policy(&saved, &draft, account), StorePolicy::Single);
        let saved = draft.clone();
        draft.provider.model = Some("other-model".to_owned());
        draft.provider.base_url = Some("https://gateway.example/v1/".to_owned());
        assert_eq!(store_policy(&saved, &draft, account), StorePolicy::Single);
        draft.provider.base_url = Some("https://gateway.example/other".to_owned());
        assert_eq!(
            store_policy(&saved, &draft, account),
            StorePolicy::SaveFirst
        );
        assert!(probe_needs_save(&saved, &draft, VoiceName::Verbatim, true));
        assert_eq!(
            store_policy(&saved, &draft, "separate"),
            StorePolicy::Single
        );
    }

    #[test]
    fn gemini_live_stays_fixed_while_inherited_chat_can_move() {
        let saved = Settings::from_toml("[provider]\nkind='gemini'").unwrap();
        let mut draft = saved.clone();
        draft.provider.base_url = saved.provider.resolved_base_url();
        assert_eq!(store_policy(&saved, &draft, "gemini"), StorePolicy::Single);
        draft.provider.base_url = Some("https://gateway.example/v1".into());
        assert_eq!(
            store_policy(&saved, &draft, "gemini"),
            StorePolicy::SaveFirst
        );
        assert!(!probe_needs_save(&saved, &draft, VoiceName::Verbatim, true));
        assert!(probe_needs_save(&saved, &draft, VoiceName::Clean, false));
        // The same account name may instead belong only to a saved gateway.
        let alias = Settings::from_toml(
            "[voice.provider]\nkind='openai-compatible'\nkey_account='gemini'\nbase_url='https://gateway.example/v1'",
        ).unwrap();
        assert!(probe_needs_save(&alias, &draft, VoiceName::Verbatim, true));
    }

    #[test]
    fn a_meeting_key_removal_reaches_shared_editors_and_only_affected_pipelines() {
        for account in ["deepgram", "gemini"] {
            let mut editor = KeySection::with_status("stt", account, KeyStatus::Stored);
            editor.paste = "stale input".into();
            editor.notice = Some(Ok("Key stored".into()));
            editor.confirm = Some(Confirm::new("Remove?", String::new(), "Remove"));
            let removed = KeyChange {
                account: account.into(),
                status: KeyStatus::Missing,
                source: "meetings",
            };
            editor.apply_change(&removed);
            assert!(!editor.stored());
            assert!(editor.paste.is_empty() && editor.confirm.is_none() && editor.notice.is_none());
            let mut saved = Settings::from_toml(&format!("[provider]\nkind='{account}'")).unwrap();
            assert!(removed.affects_pipeline(&saved));
            saved.provider.kind = ProviderKind::Openai;
            assert!(!removed.affects_pipeline(&saved));
            let mut chat = super::super::cleanup::default_provider(ProviderKind::Openai);
            chat.key_account = Some(account.into());
            saved.voice.provider = Some(chat);
            assert!(removed.affects_pipeline(&saved));
            saved.voice.default = VoiceName::Verbatim;
            assert!(!removed.affects_pipeline(&saved));
            saved.hotkey.edit_key = Some("F9".into());
            assert!(removed.affects_pipeline(&saved));
        }
    }

    #[test]
    fn status_lines_name_the_account_and_never_leak_key_material() {
        let (icon, _, text) = status_line(&egui::Visuals::dark(), &KeyStatus::Stored, "deepgram");
        assert_eq!(icon, theme::icons::CHECK);
        assert_eq!(text, "Key stored for deepgram");

        let (icon, _, text) = status_line(&egui::Visuals::dark(), &KeyStatus::Missing, "openai");
        assert_eq!(icon, theme::icons::KEY);
        assert_eq!(text, "No key for openai yet");

        let (icon, _, text) = status_line(
            &egui::Visuals::dark(),
            &KeyStatus::Backend("locked vault".to_string()),
            "openai",
        );
        assert_eq!(icon, theme::icons::WARNING);
        assert_eq!(text, "Keychain unavailable: locked vault");
    }
}
