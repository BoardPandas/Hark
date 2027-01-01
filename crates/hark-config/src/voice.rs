//! The `[voice]` settings section and cleanup-provider resolution.
//!
//! Cleanup is optional and fail-open: resolution never hard-errors. A
//! non-Verbatim voice with no resolvable provider degrades to Verbatim with a
//! warning the pipeline logs at startup. The default configuration
//! (Deepgram STT + Clean voice) must work out of the box.

use crate::groq_migration::GROQ_BASE_URL;
use crate::provider::{GEMINI_REST_BASE_URL, OPENAI_BASE_URL};
use crate::{ConfigError, Provider, ProviderKind};
use serde::{Deserialize, Serialize};

const GEMINI_CHAT_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai";

/// Which voice rewrites the transcript before injection. `Verbatim` never
/// makes a cleanup call at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VoiceName {
    Verbatim,
    Grammar,
    Clean,
    Professional,
    Casual,
    Notes,
    Concise,
    Direct,
    Plain,
    Pirate,
    Custom,
}

impl VoiceName {
    /// The kebab-case config/display label (matches the serde encoding).
    pub fn label(self) -> &'static str {
        match self {
            VoiceName::Verbatim => "verbatim",
            VoiceName::Grammar => "grammar",
            VoiceName::Clean => "clean",
            VoiceName::Professional => "professional",
            VoiceName::Casual => "casual",
            VoiceName::Notes => "notes",
            VoiceName::Concise => "concise",
            VoiceName::Direct => "direct",
            VoiceName::Plain => "plain",
            VoiceName::Pirate => "pirate",
            VoiceName::Custom => "custom",
        }
    }
}

/// The `[voice]` section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    /// The default voice for every dictation.
    pub default: VoiceName,
    /// The user's system prompt for `default = "custom"`; validated
    /// non-empty in that case.
    pub custom_prompt: String,
    /// Corrected transcripts with fewer words than this skip the cleanup
    /// call (STT always runs). 0 disables the gate.
    pub skip_below_words: u32,
    /// Discard a cleanup whose output exceeds this multiple of the input word
    /// count and inject the uncleaned transcript instead. Guards against a
    /// chatty model turning a one-line remark into a paragraph, which is a
    /// worse outcome than no cleanup at all: a missing comma costs one
    /// keystroke, invented prose has to be read and deleted. Built-in voices
    /// only (never Custom). 0 disables the check.
    pub max_expansion_ratio: f32,
    /// Explicit cleanup provider; omit to inherit from an openai/gemini STT
    /// provider (see `resolve_cleanup_provider`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<VoiceProvider>,
    /// Apps that get a voice of their own; every other app gets `default`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<AppVoice>,
}

/// One `[[voice.apps]]` rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppVoice {
    /// The name the OS gives the app: the executable without `.exe` on
    /// Windows ("slack", "OUTLOOK"), the app's own name on macOS.
    pub app: String,
    pub voice: VoiceName,
}

impl AppVoice {
    /// Letter case carries no meaning: Windows reports "OUTLOOK" for an app
    /// people write as "Outlook".
    pub fn matches(&self, app: &str) -> bool {
        self.app.trim().to_lowercase() == app.trim().to_lowercase()
    }
}

impl Voice {
    fn in_use(&self) -> impl Iterator<Item = VoiceName> + '_ {
        std::iter::once(self.default).chain(self.apps.iter().map(|rule| rule.voice))
    }

    /// Whether `name` runs anywhere: by default, or in one app.
    pub fn uses(&self, name: VoiceName) -> bool {
        self.in_use().any(|voice| voice == name)
    }

    /// The voice to resolve and test the cleanup provider with. It is the
    /// default, unless that is Verbatim and some app's voice still cleans up.
    pub fn cleanup_voice(&self) -> VoiceName {
        self.in_use()
            .find(|voice| *voice != VoiceName::Verbatim)
            .unwrap_or(VoiceName::Verbatim)
    }
}

impl Default for Voice {
    fn default() -> Self {
        Voice {
            default: VoiceName::Clean,
            custom_prompt: String::new(),
            skip_below_words: 5,
            max_expansion_ratio: 1.4,
            provider: None,
            apps: Vec::new(),
        }
    }
}

/// The optional `[voice.provider]` table. `kind` is required when the table
/// is present; everything else defaults per kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceProvider {
    /// openai | gemini | openai-compatible. Deepgram has no chat product and
    /// is rejected at validation.
    pub kind: ProviderKind,
    /// Defaults per kind; required (validated) for `openai-compatible`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Defaults to the preset model, or the server's default if it supports one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Serialized into the request only when present; the openai preset
    /// leaves it unset because the GPT-5 family rejects any non-default
    /// temperature. Gemini preset: 0.2.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Optional model-specific override. Only OpenAI's Luna gets a preset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Keychain account override for the edge where two distinct
    /// openai-compatible endpoints would otherwise share one slot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_account: Option<String>,
}

/// Per-provider default chat model.
fn default_chat_model(kind: ProviderKind) -> &'static str {
    match kind {
        // OpenAI shut gpt-5-nano down on 2026-12-11 (every call is a 404) and
        // names this as its replacement.
        ProviderKind::Openai => "gpt-6-luna",
        // Flash Lite: a cleanup pass is a short, low-temperature rewrite, and
        // the cheapest fast model that can follow the voice prompt is the
        // right tool. Measured 554 ms for a one-sentence rewrite (2026-09-17).
        ProviderKind::Gemini => "gemini-3.5-flash-lite",
        // Some compatible servers select a model for an empty ID. The
        // resolver checks endpoints known to require an explicit model.
        ProviderKind::OpenaiCompatible | ProviderKind::Deepgram => "",
    }
}

fn preset_temperature(kind: ProviderKind) -> Option<f32> {
    match kind {
        ProviderKind::Gemini => Some(0.2),
        _ => None,
    }
}

fn preset_reasoning_effort(kind: ProviderKind, model: &str) -> Option<&'static str> {
    match (kind, model) {
        // "none" is valid for Luna but not for every OpenAI model. Let
        // other pins and gateway aliases use their own defaults.
        (ProviderKind::Openai, "gpt-6-luna") => Some("none"),
        _ => None,
    }
}

/// The per-kind default chat base URL. Shared by [`VoiceProvider`] and the
/// inherit path in [`resolve_cleanup_provider`], so the two cannot drift.
fn voice_default_base_url(kind: ProviderKind) -> Option<&'static str> {
    match kind {
        ProviderKind::Openai => Some(OPENAI_BASE_URL),
        // Gemini publishes an OpenAI-compatible chat endpoint, so the same
        // adapter reaches it unchanged -- note the `/openai` suffix, which
        // the STT base URL does not carry.
        ProviderKind::Gemini => Some(GEMINI_CHAT_BASE_URL),
        // Deepgram does not speak the OpenAI chat contract hark-voice is
        // built on, so it cannot host a cleanup pass on its own key.
        ProviderKind::OpenaiCompatible | ProviderKind::Deepgram => None,
    }
}

impl VoiceProvider {
    /// The effective base URL: explicit value, else the kind's default.
    pub fn resolved_base_url(&self) -> Option<String> {
        self.base_url
            .as_deref()
            .or_else(|| voice_default_base_url(self.kind))
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(str::to_owned)
    }

    fn chat_model(&self) -> &str {
        self.model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| default_chat_model(self.kind))
    }

    /// The effective model: explicit value, else the kind's default.
    pub fn resolved_model(&self) -> String {
        self.chat_model().to_owned()
    }

    /// Known chat endpoints that require a model even when configured as
    /// OpenAI-compatible. Preserve the empty-ID convention of custom servers.
    pub fn missing_required_model(&self) -> bool {
        self.kind == ProviderKind::OpenaiCompatible
            && self.chat_model().is_empty()
            && self.base_url.as_deref().is_some_and(|url| {
                let base = url.trim().trim_end_matches('/');
                [OPENAI_BASE_URL, GEMINI_CHAT_BASE_URL, GROQ_BASE_URL]
                    .iter()
                    .any(|known| base.eq_ignore_ascii_case(known))
            })
    }

    /// Explicit temperature wins; otherwise the kind's preset.
    pub fn resolved_temperature(&self) -> Option<f32> {
        self.temperature.or_else(|| preset_temperature(self.kind))
    }

    /// Explicit effort wins; otherwise use the selected model's preset.
    pub fn resolved_reasoning_effort(&self) -> Option<String> {
        self.reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|effort| !effort.is_empty())
            .or_else(|| preset_reasoning_effort(self.kind, self.chat_model()))
            .map(str::to_owned)
    }
}

pub(crate) fn validate(voice: &Voice) -> Result<(), ConfigError> {
    if voice.default == VoiceName::Custom && voice.custom_prompt.trim().is_empty() {
        return Err(ConfigError::Invalid(
            "voice.default = \"custom\" requires a non-empty voice.custom_prompt".to_string(),
        ));
    }
    if voice.uses(VoiceName::Custom) && voice.custom_prompt.trim().is_empty() {
        return Err(ConfigError::Invalid(
            "a voice.apps entry uses \"custom\", which requires a non-empty voice.custom_prompt"
                .to_string(),
        ));
    }
    for (i, rule) in voice.apps.iter().enumerate() {
        if rule.app.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "every voice.apps entry needs an app name".to_string(),
            ));
        }
        if voice.apps[..i]
            .iter()
            .any(|earlier| earlier.matches(&rule.app))
        {
            return Err(ConfigError::Invalid(format!(
                "voice.apps lists \"{}\" more than once",
                rule.app.trim()
            )));
        }
    }
    // NaN is spelled out rather than folded into a negated comparison: TOML
    // accepts `nan`, and it must be rejected here instead of silently
    // disabling the guard at the call site.
    let ratio = voice.max_expansion_ratio;
    if ratio.is_nan() || (ratio != 0.0 && ratio < 1.0) {
        return Err(ConfigError::Invalid(format!(
            "voice.max_expansion_ratio must be 0 (disabled) or at least 1.0; got {ratio}"
        )));
    }
    if let Some(p) = &voice.provider {
        if p.kind == ProviderKind::Deepgram {
            return Err(ConfigError::Invalid(
                "voice.provider.kind = \"deepgram\" is invalid: Deepgram has no \
                 chat-completions product"
                    .to_string(),
            ));
        }
        if p.kind == ProviderKind::OpenaiCompatible && p.base_url.is_none() {
            return Err(ConfigError::Invalid(
                "voice.provider.kind = \"openai-compatible\" requires an explicit \
                 voice.provider.base_url"
                    .to_string(),
            ));
        }
    }
    Ok(())
}

/// Where the pipeline gets the cleanup API key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupKeySource {
    /// Inherit path: reuse the already-resolved STT key; the keychain is
    /// never read a second time.
    ReuseSttKey,
    /// Resolve via the cleanup env override or the OS keychain, under this
    /// account name (the provider label, unless `key_account` overrides it).
    Account(String),
}

/// A fully-resolved cleanup provider: everything the pipeline needs to build
/// the adapter except the key itself. Debug is safe: no key material here.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedCleanupProvider {
    pub kind: ProviderKind,
    pub base_url: String,
    pub model: String,
    pub temperature: Option<f32>,
    pub reasoning_effort: Option<String>,
    pub key_source: CleanupKeySource,
}

/// The outcome of cleanup-provider resolution at pipeline build.
#[derive(Debug, Clone, PartialEq)]
pub enum CleanupResolution {
    /// The effective voice is Verbatim: no provider needed, no call made.
    Verbatim,
    /// A usable cleanup provider.
    Resolved(ResolvedCleanupProvider),
    /// A non-Verbatim voice with no resolvable provider: the pipeline logs
    /// `reason` once at startup and runs Verbatim.
    VerbatimWithWarning { reason: String },
}

/// Resolve the cleanup provider. Pure: unit-testable without keychain or
/// network. Rules, in order:
///
/// 1. Effective voice Verbatim: no provider, no warning.
/// 2. Explicit `[voice.provider]` wins; its key account is `key_account`
///    when set, else the kind's label.
/// 3. Absent: an openai/gemini STT provider is inherited (same kind, chat
///    URL or gateway override, default chat model and presets) and the
///    already-resolved STT key is reused. An openai-compatible STT endpoint
///    is NOT inherited: speaking /audio/transcriptions does not imply
///    /chat/completions.
/// 4. Otherwise degrade to Verbatim with a warning.
pub fn resolve_cleanup_provider(
    stt: &Provider,
    voice: &Voice,
    effective_voice: VoiceName,
) -> CleanupResolution {
    if effective_voice == VoiceName::Verbatim {
        return CleanupResolution::Verbatim;
    }
    if let Some(p) = &voice.provider {
        // Validation already rejected deepgram and base_url-less
        // openai-compatible tables; degrade defensively if it was skipped.
        let Some(base_url) = p.resolved_base_url() else {
            return CleanupResolution::VerbatimWithWarning {
                reason: format!(
                    "Set a base URL for the \"{}\" cleanup provider in Settings.",
                    p.kind.label()
                ),
            };
        };
        // Keep old settings loadable even when optional cleanup cannot run.
        if p.missing_required_model() {
            return CleanupResolution::VerbatimWithWarning {
                reason: "This endpoint requires a chat model. \
                         Set one under Cleanup provider in Settings."
                    .into(),
            };
        }
        let account = p
            .key_account
            .clone()
            .unwrap_or_else(|| p.kind.label().to_string());
        return CleanupResolution::Resolved(ResolvedCleanupProvider {
            kind: p.kind,
            base_url,
            model: p.resolved_model(),
            temperature: p.resolved_temperature(),
            reasoning_effort: p.resolved_reasoning_effort(),
            key_source: CleanupKeySource::Account(account),
        });
    }
    match stt.kind {
        // One key covers both transcription and cleanup.
        // OpenAI with Live transcribe on is still OpenAI here: the realtime
        // model hands back a verbatim transcript, and gpt-6-luna cleans it.
        ProviderKind::Openai | ProviderKind::Gemini => {
            let model = default_chat_model(stt.kind);
            // Earlier Settings showed the Gemini REST URL as the speech
            // default. A saved copy needs the chat suffix just like an
            // unset URL. Keep all actual gateway overrides intact.
            let base_url = stt.base_url.as_deref().filter(|url| {
                let base = url.trim().trim_end_matches('/');
                stt.kind != ProviderKind::Gemini || !base.eq_ignore_ascii_case(GEMINI_REST_BASE_URL)
            });
            CleanupResolution::Resolved(ResolvedCleanupProvider {
                kind: stt.kind,
                base_url: base_url
                    .or_else(|| voice_default_base_url(stt.kind))
                    .expect("openai/gemini always resolve a chat base URL")
                    .to_owned(),
                model: model.to_owned(),
                temperature: preset_temperature(stt.kind),
                reasoning_effort: preset_reasoning_effort(stt.kind, model).map(str::to_owned),
                key_source: CleanupKeySource::ReuseSttKey,
            })
        }
        ProviderKind::Deepgram | ProviderKind::OpenaiCompatible => {
            CleanupResolution::VerbatimWithWarning {
                reason: format!(
                    "Hark has no chat preset for the \"{}\" speech provider. \
                     Choose a cleanup provider in Settings.",
                    stt.kind.label()
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;

    fn resolve(s: &Settings) -> CleanupResolution {
        resolve_cleanup_provider(&s.provider, &s.voice, s.voice.default)
    }

    fn resolved(s: &Settings) -> ResolvedCleanupProvider {
        match resolve(s) {
            CleanupResolution::Resolved(p) => p,
            other => panic!("expected Resolved, got {other:?}"),
        }
    }

    #[test]
    fn app_voices_survive_a_save_and_match_whatever_the_case() {
        let s = Settings::from_toml(
            "[voice]\ndefault = \"verbatim\"\n\
             [voice.provider]\nkind = \"openai\"\n\
             [[voice.apps]]\napp = \"slack\"\nvoice = \"casual\"\n\
             [[voice.apps]]\napp = \"OUTLOOK\"\nvoice = \"professional\"",
        )
        .unwrap();
        let back = Settings::from_toml(&s.to_toml().unwrap()).unwrap();
        assert_eq!(back.voice, s.voice);
        assert!(back.voice.apps[1].matches(" Outlook "));
        assert!(!back.voice.apps[0].matches("slackbot"));
        assert!(back.voice.uses(VoiceName::Casual) && !back.voice.uses(VoiceName::Clean));
        assert_eq!(back.voice.cleanup_voice(), VoiceName::Casual);
        assert_eq!(Voice::default().cleanup_voice(), VoiceName::Clean);
        // A file that never mentions apps stays free of them.
        assert!(!Settings::default()
            .to_toml()
            .unwrap()
            .contains("voice.apps"));
    }

    #[test]
    fn app_voices_reject_blank_names_duplicates_and_a_promptless_custom() {
        for (rules, why) in [
            (vec![("  ", "casual")], "app name"),
            (
                vec![("slack", "casual"), ("Slack", "clean")],
                "more than once",
            ),
            (vec![("slack", "custom")], "custom_prompt"),
        ] {
            let toml: String = rules
                .iter()
                .map(|(app, voice)| {
                    format!("[[voice.apps]]\napp = \"{app}\"\nvoice = \"{voice}\"\n")
                })
                .collect();
            let error = Settings::from_toml(&toml).unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn default_config_degrades_to_verbatim_with_warning() {
        // Default config is Deepgram STT + Clean voice: must load fine and
        // resolve to a warning, never a hard error.
        let s = Settings::from_toml("").expect("defaults load");
        assert_eq!(s.voice.default, VoiceName::Clean);
        assert_eq!(s.voice.skip_below_words, 5);
        assert!(s.voice.provider.is_none());
        match resolve(&s) {
            CleanupResolution::VerbatimWithWarning { reason } => {
                assert!(reason.contains("deepgram"));
                assert!(reason.contains("cleanup provider"));
                assert!(reason.ends_with('.'));
            }
            other => panic!("expected VerbatimWithWarning, got {other:?}"),
        }
    }

    #[test]
    fn openai_stt_is_inherited_with_presets_and_key_reuse() {
        let s = Settings::from_toml("[provider]\nkind = \"openai\"").expect("parses");
        match resolve(&s) {
            CleanupResolution::Resolved(p) => {
                assert_eq!(p.kind, ProviderKind::Openai);
                assert_eq!(p.base_url, "https://api.openai.com/v1");
                assert_eq!(p.model, "gpt-6-luna");
                assert_eq!(p.temperature, None, "GPT-5 family: temperature stays unset");
                assert_eq!(p.reasoning_effort.as_deref(), Some("none"));
                assert_eq!(p.key_source, CleanupKeySource::ReuseSttKey);
            }
            other => panic!("expected Resolved, got {other:?}"),
        }
    }

    #[test]
    fn openai_live_transcribe_still_inherits_openai_cleanup() {
        // The realtime model returns a verbatim transcript; the voice runs on
        // the same key exactly as it does for batch OpenAI.
        let s = Settings::from_toml("[provider]\nkind = \"openai\"\nlive = true").unwrap();
        match resolve(&s) {
            CleanupResolution::Resolved(p) => {
                assert_eq!(p.kind, ProviderKind::Openai);
                assert_eq!(p.model, "gpt-6-luna");
                assert_eq!(p.key_source, CleanupKeySource::ReuseSttKey);
            }
            other => panic!("expected Resolved, got {other:?}"),
        }
    }

    #[test]
    fn inherit_carries_a_custom_stt_base_url() {
        let s = Settings::from_toml(
            "[provider]\nkind = \"openai\"\nbase_url = \"http://localhost:9000/v1\"",
        )
        .expect("parses");
        match resolve(&s) {
            CleanupResolution::Resolved(p) => {
                assert_eq!(p.base_url, "http://localhost:9000/v1");
            }
            other => panic!("expected Resolved, got {other:?}"),
        }
    }

    #[test]
    fn openai_compatible_stt_is_not_inherited() {
        // Speaking /audio/transcriptions does not imply /chat/completions.
        let s = Settings::from_toml(
            "[provider]\nkind = \"openai-compatible\"\nbase_url = \"http://localhost:8000/v1\"",
        )
        .expect("parses");
        match resolve(&s) {
            CleanupResolution::VerbatimWithWarning { reason } => {
                assert!(reason.contains("openai-compatible"));
            }
            other => panic!("expected VerbatimWithWarning, got {other:?}"),
        }
    }

    #[test]
    fn gemini_hosts_cleanup_on_its_own_key() {
        // Selecting Gemini used to silently drop the configured voice, because
        // it was grouped with Deepgram as "cannot host chat cleanup". It
        // publishes an OpenAI-compatible chat endpoint, so it can.
        let s = Settings::from_toml("[provider]\nkind = \"gemini\"").unwrap();
        match resolve_cleanup_provider(&s.provider, &s.voice, s.voice.default) {
            CleanupResolution::Resolved(r) => {
                assert_eq!(r.kind, ProviderKind::Gemini);
                assert_eq!(r.model, "gemini-3.5-flash-lite");
                assert_eq!(
                    r.base_url,
                    "https://generativelanguage.googleapis.com/v1beta/openai"
                );
                assert!(matches!(r.key_source, CleanupKeySource::ReuseSttKey));
            }
            other => panic!("expected a resolved cleanup provider, got {other:?}"),
        }
    }

    #[test]
    fn inherited_gemini_cleanup_corrects_only_the_old_rest_hint() {
        let mut s = Settings::from_toml("[provider]\nkind = \"gemini\"").unwrap();
        let default = resolved(&s);
        for url in [
            GEMINI_REST_BASE_URL.to_owned(),
            format!("{GEMINI_REST_BASE_URL}/"),
        ] {
            s.provider.base_url = Some(url);
            assert_eq!(resolved(&s), default);
        }
        for url in [GEMINI_CHAT_BASE_URL, "https://gateway.example/v1beta"] {
            s.provider.base_url = Some(url.to_owned());
            assert_eq!(resolved(&s).base_url, url);
        }
        let explicit = Settings::from_toml(&format!(
            "[voice.provider]\nkind = \"gemini\"\nbase_url = \"{GEMINI_REST_BASE_URL}\""
        ))
        .unwrap();
        assert_eq!(resolved(&explicit).base_url, GEMINI_REST_BASE_URL);
    }

    #[test]
    fn verbatim_voice_never_resolves_a_provider() {
        // Even with a perfectly good explicit provider table.
        let s = Settings::from_toml(
            r#"
            [provider]
            kind = "openai"

            [voice]
            default = "verbatim"

            [voice.provider]
            kind = "gemini"
            "#,
        )
        .expect("parses");
        assert_eq!(resolve(&s), CleanupResolution::Verbatim);
    }

    #[test]
    fn explicit_provider_table_wins_over_inherit() {
        let s = Settings::from_toml(
            r#"
            [provider]
            kind = "gemini"

            [voice.provider]
            kind = "openai"
            "#,
        )
        .expect("parses");
        match resolve(&s) {
            CleanupResolution::Resolved(p) => {
                assert_eq!(p.kind, ProviderKind::Openai);
                assert_eq!(p.model, "gpt-6-luna");
                // Explicit table resolves its own key; no STT reuse.
                assert_eq!(
                    p.key_source,
                    CleanupKeySource::Account("openai".to_string())
                );
            }
            other => panic!("expected Resolved, got {other:?}"),
        }
    }

    #[test]
    fn explicit_values_override_kind_presets() {
        let s = Settings::from_toml(
            r#"
            [voice.provider]
            kind = "openai"
            model = "gpt-4.1-mini"
            temperature = 0.5
            "#,
        )
        .expect("parses");
        match resolve(&s) {
            CleanupResolution::Resolved(p) => {
                assert_eq!(p.model, "gpt-4.1-mini");
                assert_eq!(p.temperature, Some(0.5));
                assert_eq!(p.reasoning_effort, None);
            }
            other => panic!("expected Resolved, got {other:?}"),
        }
    }

    #[test]
    fn openai_effort_follows_the_model_and_respects_explicit_overrides() {
        let mut s = Settings::from_toml("[voice.provider]\nkind = \"openai\"").unwrap();
        for (model, preset) in [
            ("gpt-5-mini", None),
            ("gpt-5-mini-2025-08-07", None),
            ("gateway-model", None),
            ("gpt-6-luna", Some("none")),
        ] {
            s.voice.provider.as_mut().unwrap().model = Some(model.into());
            let p = resolved(&s);
            assert_eq!(p.model, model);
            assert_eq!(p.reasoning_effort.as_deref(), preset, "{model}");
        }
        s.voice.provider.as_mut().unwrap().reasoning_effort = Some("low".into());
        assert_eq!(resolved(&s).reasoning_effort.as_deref(), Some("low"));
    }

    #[test]
    fn known_compatible_endpoints_require_a_model_without_breaking_settings_load() {
        for url in [
            "https://API.OPENAI.COM/v1/",
            GEMINI_CHAT_BASE_URL,
            GROQ_BASE_URL,
        ] {
            let mut s = Settings::from_toml(&format!(
                "[voice.provider]\nkind = \"openai-compatible\"\nbase_url = \"{url}\""
            ))
            .unwrap();
            for model in [None, Some("   ".into())] {
                s.voice.provider.as_mut().unwrap().model = model;
                let CleanupResolution::VerbatimWithWarning { reason } = resolve(&s) else {
                    panic!("a model is required for {url}");
                };
                assert!(reason.contains("chat model"));
                assert!(!reason.contains(url));
            }
            s.voice.provider.as_mut().unwrap().model = Some("chat-pin".into());
            assert_eq!(resolved(&s).model, "chat-pin");
        }
    }

    #[test]
    fn key_account_override_is_honored() {
        let s = Settings::from_toml(
            r#"
            [voice.provider]
            kind = "openai-compatible"
            base_url = "http://localhost:8000/v1"
            key_account = "my-alt-endpoint"
            "#,
        )
        .expect("parses");
        match resolve(&s) {
            CleanupResolution::Resolved(p) => {
                assert_eq!(
                    p.key_source,
                    CleanupKeySource::Account("my-alt-endpoint".to_string())
                );
                assert_eq!(p.base_url, "http://localhost:8000/v1");
                assert_eq!(p.model, "", "openai-compatible has no default model");
            }
            other => panic!("expected Resolved, got {other:?}"),
        }
    }

    #[test]
    fn cleanup_key_accounts_match_stable_provider_labels() {
        // Changing a label would orphan the corresponding keychain account.
        for (kind, label) in [
            (ProviderKind::Openai, "openai"),
            (ProviderKind::Gemini, "gemini"),
            (ProviderKind::OpenaiCompatible, "openai-compatible"),
        ] {
            let voice = Voice {
                provider: Some(VoiceProvider {
                    kind,
                    base_url: Some("http://localhost:8000/v1".to_string()),
                    model: None,
                    temperature: None,
                    reasoning_effort: None,
                    key_account: None,
                }),
                ..Voice::default()
            };
            match resolve_cleanup_provider(&Provider::default(), &voice, VoiceName::Clean) {
                CleanupResolution::Resolved(p) => {
                    assert_eq!(p.key_source, CleanupKeySource::Account(label.to_string()));
                }
                other => panic!("expected Resolved for {label}, got {other:?}"),
            }
        }
    }

    #[test]
    fn max_expansion_ratio_defaults_and_parses() {
        assert_eq!(
            Settings::from_toml("").unwrap().voice.max_expansion_ratio,
            1.4
        );
        let s = Settings::from_toml("[voice]\nmax_expansion_ratio = 1.15").expect("parses");
        assert_eq!(s.voice.max_expansion_ratio, 1.15);
        // 0 is the documented "disabled" value, mirroring skip_below_words.
        assert_eq!(
            Settings::from_toml("[voice]\nmax_expansion_ratio = 0.0")
                .expect("zero disables")
                .voice
                .max_expansion_ratio,
            0.0
        );
    }

    #[test]
    fn a_ratio_below_one_or_nan_is_rejected() {
        // Below 1.0 would reject every cleanup that adds a single word,
        // silently disabling the feature it looks like it is tuning.
        for bad in ["0.8", "-1.0", "nan"] {
            let err = Settings::from_toml(&format!("[voice]\nmax_expansion_ratio = {bad}"))
                .expect_err("must be rejected");
            assert!(
                matches!(err, ConfigError::Invalid(_)),
                "{bad} must be invalid"
            );
            assert!(err.to_string().contains("max_expansion_ratio"));
        }
    }

    #[test]
    fn deepgram_as_cleanup_provider_is_rejected() {
        let err = Settings::from_toml("[voice.provider]\nkind = \"deepgram\"")
            .expect_err("deepgram cleanup must be rejected");
        assert!(matches!(err, ConfigError::Invalid(_)));
        assert!(err.to_string().contains("deepgram"));
    }

    #[test]
    fn custom_voice_requires_a_prompt() {
        let err = Settings::from_toml("[voice]\ndefault = \"custom\"")
            .expect_err("custom without prompt must be rejected");
        assert!(matches!(err, ConfigError::Invalid(_)));

        let blank = Settings::from_toml("[voice]\ndefault = \"custom\"\ncustom_prompt = \"  \"")
            .expect_err("blank prompt must be rejected");
        assert!(matches!(blank, ConfigError::Invalid(_)));

        let s = Settings::from_toml(
            "[voice]\ndefault = \"custom\"\ncustom_prompt = \"Rewrite as a pirate.\"",
        )
        .expect("custom with prompt is valid");
        assert_eq!(s.voice.default, VoiceName::Custom);
    }

    #[test]
    fn openai_compatible_cleanup_requires_base_url() {
        let err = Settings::from_toml("[voice.provider]\nkind = \"openai-compatible\"")
            .expect_err("missing base_url must be rejected");
        assert!(matches!(err, ConfigError::Invalid(_)));
    }

    #[test]
    fn voice_section_parses_all_keys() {
        let s = Settings::from_toml(
            r#"
            [voice]
            default = "professional"
            skip_below_words = 3

            [voice.provider]
            kind = "gemini"
            model = "gemini-3.5-flash"
            reasoning_effort = "low"
            "#,
        )
        .expect("parses");
        assert_eq!(s.voice.default, VoiceName::Professional);
        assert_eq!(s.voice.skip_below_words, 3);
        match resolve(&s) {
            CleanupResolution::Resolved(p) => {
                assert_eq!(p.model, "gemini-3.5-flash");
                assert_eq!(p.reasoning_effort.as_deref(), Some("low"));
                assert_eq!(p.temperature, Some(0.2), "gemini preset still applies");
            }
            other => panic!("expected Resolved, got {other:?}"),
        }
    }
}
