//! The worker's parts, built from settings before the threads start: the
//! invocation expander, the cleanup plan, the on-device plan, the streaming
//! adapter, and the window and injection parameters.

use crate::{local, worker};
use hark_audio::WindowParams;
use hark_config::Settings;
use hark_inject::{InjectSettings, Strategy};
use hark_stt::ProviderConfig;

/// Build the invocation expander from the configured triggers (same
/// parallel-enums pattern as `provider_config` for the STT kinds).
///
/// The matcher is a **derived artifact**: it is rebuilt from the TOML on
/// every pipeline start and never cached anywhere, so the config file stays
/// the single owner (LL-G `architecture/transient-cache-without-drift`).
/// Entries that cannot arm are skipped by the expander itself; only the
/// counts are logged, never a phrase or an expansion.
pub(crate) fn build_expander(invocations: &hark_config::Invocations) -> hark_spellbook::Expander {
    let entries: Vec<(String, Vec<String>, String, hark_spellbook::Scope)> = invocations
        .entries
        .iter()
        .map(|i| {
            let scope = match i.scope {
                hark_config::Scope::Utterance => hark_spellbook::Scope::Utterance,
                hark_config::Scope::Anywhere => hark_spellbook::Scope::Anywhere,
            };
            (
                i.phrase.clone(),
                i.aliases.clone(),
                i.expansion.clone(),
                scope,
            )
        })
        .collect();
    let expander = hark_spellbook::Expander::with_aliases(&entries);
    if expander.skipped() > 0 {
        log::warn!(
            "{} invocation(s) will not fire (need {}+ words, a non-empty expansion, \
             and a trigger no earlier entry already uses); {} armed",
            expander.skipped(),
            hark_spellbook::MIN_TRIGGER_WORDS,
            expander.armed()
        );
    } else if expander.armed() > 0 {
        log::info!("{} invocation(s) armed", expander.armed());
    }
    if expander.skipped_aliases() > 0 {
        log::warn!(
            "{} invocation alternate(s) ignored (need {}+ words and a phrase no earlier \
             trigger or alternate already uses)",
            expander.skipped_aliases(),
            hark_spellbook::MIN_TRIGGER_WORDS,
        );
    }
    expander
}

/// Map the config-side voice name onto the voice crate's enum (same parallel
/// -enums pattern as `provider_config` for the STT kinds).
fn effective_voice(name: hark_config::VoiceName) -> hark_voice::Voice {
    match name {
        hark_config::VoiceName::Verbatim => hark_voice::Voice::Verbatim,
        hark_config::VoiceName::Grammar => hark_voice::Voice::Grammar,
        hark_config::VoiceName::Clean => hark_voice::Voice::Clean,
        hark_config::VoiceName::Professional => hark_voice::Voice::Professional,
        hark_config::VoiceName::Casual => hark_voice::Voice::Casual,
        hark_config::VoiceName::Notes => hark_voice::Voice::Notes,
        hark_config::VoiceName::Concise => hark_voice::Voice::Concise,
        hark_config::VoiceName::Direct => hark_voice::Voice::Direct,
        hark_config::VoiceName::Plain => hark_voice::Voice::Plain,
        hark_config::VoiceName::Pirate => hark_voice::Voice::Pirate,
        hark_config::VoiceName::Custom => hark_voice::Voice::Custom,
    }
}

/// Build the same adapter configuration for dictation and Settings' connection test.
/// The test can request a different voice when the default is Verbatim.
pub fn cleanup_config(
    settings: &Settings,
    resolved: &hark_config::ResolvedCleanupProvider,
    voice: hark_config::VoiceName,
    api_key: String,
) -> hark_voice::openai_compatible::CleanupConfig {
    hark_voice::openai_compatible::CleanupConfig {
        label: resolved.kind.label().to_string(),
        base_url: resolved.base_url.clone(),
        model: resolved.model.clone(),
        api_key,
        temperature: resolved.temperature,
        reasoning_effort: resolved.reasoning_effort.clone(),
        voice: effective_voice(voice),
        custom_prompt: settings.voice.custom_prompt.clone(),
        spellbook_terms: settings.spellbook.terms(),
    }
}

/// Build the optional cleanup step: the default voice and each app's own. They
/// share one provider and key, read once, and differ only in the prompt.
pub(crate) fn build_cleanup(
    settings: &Settings,
    client: reqwest::blocking::Client,
    stt_api_key: &str,
) -> worker::Cleanup {
    let account = cleanup_account(settings, stt_api_key);
    let plan = |voice| {
        let (resolved, api_key) = account.as_ref()?;
        cleanup_plan(settings, client.clone(), resolved, api_key, voice)
    };
    let apps: Vec<_> = settings
        .voice
        .apps
        .iter()
        .map(|rule| worker::AppVoice {
            rule: rule.clone(),
            plan: plan(rule.voice),
        })
        .collect();
    if !apps.is_empty() {
        // Which apps they are is the user's business, not the log's.
        log::info!("{} app(s) have a voice of their own", apps.len());
    }
    worker::Cleanup {
        default: plan(settings.voice.default),
        apps,
    }
}

/// The provider and key cleanup runs on. Fail-open at every layer
/// (unresolvable provider, missing key): warn once and return None, which the
/// worker treats as Verbatim. The pipeline must start regardless; STT keeps
/// working when the optional feature cannot.
fn cleanup_account(
    settings: &Settings,
    stt_api_key: &str,
) -> Option<(hark_config::ResolvedCleanupProvider, String)> {
    use hark_config::{CleanupKeySource, CleanupResolution};

    let resolved = match hark_config::resolve_cleanup_provider(
        &settings.provider,
        &settings.voice,
        settings.voice.cleanup_voice(),
    ) {
        CleanupResolution::Verbatim => return None,
        CleanupResolution::VerbatimWithWarning { reason } => {
            log::warn!("cleanup disabled: {reason}");
            return None;
        }
        CleanupResolution::Resolved(r) => r,
    };

    let api_key = match &resolved.key_source {
        // The "share one provider+key" case: no second keychain read.
        CleanupKeySource::ReuseSttKey => stt_api_key.to_string(),
        CleanupKeySource::Account(account) => {
            match hark_keychain::resolve_key_for(hark_keychain::CLEANUP_ENV_OVERRIDE, account) {
                Ok(k) => k,
                Err(e) => {
                    log::warn!("cleanup key unavailable ({e}); running verbatim");
                    return None;
                }
            }
        }
    };

    // Local Primary can start without a speech key. Inheriting that empty
    // credential must not send transcripts to an unauthenticated endpoint.
    if api_key.trim().is_empty() {
        log::warn!("cleanup key missing; running verbatim");
        return None;
    }
    Some((resolved, api_key))
}

/// The text provider and its key for calls that are not a voice: meeting notes,
/// speaker names, Spellbook suggestions, edits of the selected text. The same
/// provider cleanup uses, even when every voice is Verbatim. Reads the OS
/// keychain, so never per frame. The error says what to fix, in words for the
/// user.
pub fn text_provider(settings: &Settings) -> Result<hark_voice::SummaryConfig, String> {
    use hark_config::{CleanupKeySource, CleanupResolution};

    let resolved = match hark_config::resolve_cleanup_provider(
        &settings.provider,
        &settings.voice,
        hark_config::VoiceName::Notes,
    ) {
        CleanupResolution::Resolved(r) => r,
        CleanupResolution::VerbatimWithWarning { reason } => return Err(reason),
        CleanupResolution::Verbatim => return Err("no text provider is configured".to_string()),
    };
    let api_key = match &resolved.key_source {
        CleanupKeySource::ReuseSttKey => hark_keychain::resolve_key(settings.provider.kind.label()),
        CleanupKeySource::Account(account) => {
            hark_keychain::resolve_key_for(hark_keychain::CLEANUP_ENV_OVERRIDE, account)
        }
    }
    .map_err(|e| e.to_string())?;
    Ok(hark_voice::SummaryConfig {
        label: resolved.kind.label().to_string(),
        base_url: resolved.base_url.clone(),
        model: resolved.model.clone(),
        api_key,
        temperature: resolved.temperature,
        reasoning_effort: resolved.reasoning_effort.clone(),
    })
}

/// The provider that edits the selected text, or why there is none, in words
/// for the user. Looked up only when the shortcut is on: it reads the keychain.
pub(crate) fn build_editor(
    settings: &Settings,
    client: reqwest::blocking::Client,
) -> Result<worker::Editor, String> {
    if settings.hotkey.effective_edit_key().is_none() {
        return Err("editing the selected text is off".to_string());
    }
    let cfg = text_provider(settings).inspect_err(|e| {
        log::warn!("the edit shortcut has no text provider: {e}");
    })?;
    log::info!("edit shortcut: provider={} model={}", cfg.label, cfg.model);
    Ok(Box::new(move |instruction, selection| {
        hark_voice::edit_selection(&client, &cfg, instruction, selection)
    }))
}

/// One voice's cleanup step. `None` for Verbatim, which never makes a call.
fn cleanup_plan(
    settings: &Settings,
    client: reqwest::blocking::Client,
    resolved: &hark_config::ResolvedCleanupProvider,
    api_key: &str,
    voice: hark_config::VoiceName,
) -> Option<worker::CleanupPlan> {
    if voice == hark_config::VoiceName::Verbatim {
        return None;
    }
    let config = cleanup_config(settings, resolved, voice, api_key.to_string());
    let voice = config.voice;
    let adapter = match hark_voice::openai_compatible::OpenAiCompatibleChat::new(&config, client) {
        Ok(a) => a,
        Err(e) => {
            log::warn!("cleanup adapter build failed ({e}); running verbatim");
            return None;
        }
    };

    // A shared base URL relies on the speech warm-up. A different base URL
    // gets its own GET, even if it happens to be on the same host.
    let prewarm_url = (settings.provider.resolved_base_url().as_deref()
        != Some(resolved.base_url.as_str()))
    .then(|| resolved.base_url.clone());

    log::info!(
        "cleanup: voice={} provider={} model={}, gate: skip below {} words, \
         reject above {}x input words",
        voice.name(),
        resolved.kind.label(),
        resolved.model,
        settings.voice.skip_below_words,
        settings.voice.max_expansion_ratio
    );
    Some(worker::CleanupPlan {
        cleaner: Box::new(adapter),
        voice,
        model: resolved.model.clone(),
        skip_below_words: settings.voice.skip_below_words,
        max_expansion_ratio: settings.voice.max_expansion_ratio,
        prewarm_url,
    })
}

/// Build the on-device plan, or `None` when local STT is off or unusable.
///
/// Fail-open like `build_cleanup`: an unknown model id or a missing data
/// directory warns and degrades to cloud-only rather than refusing to start.
/// The one exception is primary mode, where degrading silently would leave
/// the user with no engine at all — so that case logs an error, and the
/// worker's policy surfaces it on the first dictation.
pub(crate) fn build_local(settings: &Settings) -> Option<local::LocalPlan> {
    let cfg = &settings.local_stt;
    if !cfg.mode.uses_local() {
        return None;
    }
    if !hark_local_stt::LocalEngine::is_available() {
        log::warn!(
            "local STT is set to {} but this build has no on-device engine",
            cfg.mode.label()
        );
        return None;
    }
    let (spec, dir) = match hark_local_stt::resolve(&cfg.model) {
        Ok(pair) => pair,
        Err(e) => {
            log::error!("local STT unavailable: {e}");
            return None;
        }
    };
    let plan = local::LocalPlan::new(cfg.mode, spec, dir, cfg.threads);
    if !plan.is_ready() {
        log::warn!(
            "local model {} is not downloaded yet; mode={}",
            spec.id,
            cfg.mode.label()
        );
    }
    Some(plan)
}

/// The batch adapter for this run, on the shared client so it reuses the
/// connection the pre-warm opened. `None` in primary mode, which never contacts
/// a provider and so must not require a key (that is the whole point of "I
/// don't want to use a cloud model").
pub(crate) fn batch_adapter(
    local_stt: &hark_config::LocalStt,
    local_ready: bool,
    cfg: &ProviderConfig,
    client: reqwest::blocking::Client,
) -> Result<Option<Box<dyn hark_stt::SttProvider>>, hark_stt::SttError> {
    if !local_stt.mode.uses_cloud() {
        log::info!("local STT is primary; no cloud provider will be contacted");
        return Ok(None);
    }
    // A ready local fallback earns the cloud a *shorter* leash: the full 15 s
    // timeout plus on-device decoding would make a rescued dictation slower
    // than no fallback at all. The adapter sets it on each request, where it
    // replaces the client's own timeout.
    if local_stt.mode == hark_config::LocalMode::Fallback && local_ready {
        let leash_ms = local_stt.fallback_after_ms;
        log::info!("on-device fallback armed; cloud requests capped at {leash_ms} ms");
        return hark_stt::build_with_total_timeout(cfg, client, leash_ms).map(Some);
    }
    hark_stt::build(cfg, client).map(Some)
}

/// The streaming adapter for this run, if the provider has one. Gated on the
/// same `uses_cloud` as the batch adapter: primary local mode promises no
/// provider is contacted, and a live session opened on key-down would break
/// that promise before a single sample was sent. So `build` is not even
/// called there, whichever live provider is configured.
pub(crate) fn live_adapter(
    mode: hark_config::LocalMode,
    cfg: &ProviderConfig,
    build: impl FnOnce(&ProviderConfig) -> Option<Box<dyn hark_stt::LiveStt>>,
) -> Option<Box<dyn hark_stt::LiveStt>> {
    mode.uses_cloud().then(|| build(cfg)).flatten()
}

pub(crate) fn window_params(audio: &hark_config::Audio) -> WindowParams {
    WindowParams {
        preroll_ms: audio.preroll_ms,
        tail_ms: audio.tail_ms,
        max_hold_s: audio.max_hold_s,
        min_speech_ms: audio.min_speech_ms,
        silence_rms: audio.silence_rms,
    }
}

pub(crate) fn inject_settings(inject: &hark_config::Inject) -> InjectSettings {
    InjectSettings {
        strategy: match inject.strategy {
            hark_config::InjectStrategy::Clipboard => Strategy::Clipboard,
            hark_config::InjectStrategy::Type => Strategy::Type,
        },
        set_paste_delay_ms: inject.set_paste_delay_ms,
        paste_restore_delay_ms: inject.paste_restore_delay_ms,
        clipboard_retries: inject.clipboard_retries,
    }
}

/// The blocking HTTP base URL used by the finished-clip route or by cleanup
/// when it shares that URL. Gemini replays over WebSockets, so only a resolved
/// cleanup plan that relies on the shared warm-up can use this HTTP connection.
pub(crate) fn speech_prewarm_url(
    fallback: &ProviderConfig,
    cleanup: Option<&worker::CleanupPlan>,
) -> Option<String> {
    let shared_cleanup = cleanup.is_some_and(|plan| plan.prewarm_url.is_none());
    (fallback.kind != hark_stt::ProviderKind::GeminiLive || shared_cleanup)
        .then(|| fallback.base_url.clone())
}
