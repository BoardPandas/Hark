use hark_config::Provider;
use hark_stt::{gemini_live::TranscribeMode, ProviderConfig, ProviderKind};

/// Both probes time a named batch model. Silently falling back from a live
/// pin would measure a different model than the one requested.
pub fn config(
    api_key: String,
    model: Option<String>,
    bias_terms: Vec<String>,
) -> Result<ProviderConfig, &'static str> {
    let provider = Provider {
        kind: hark_config::ProviderKind::Openai,
        model: model.map(|name| name.trim().to_owned()),
        ..Provider::default()
    };
    if provider.uses_live_transcribe() {
        return Err("choose a batch model or use openai_live_probe for realtime transcription");
    }
    Ok(ProviderConfig {
        kind: if provider.uses_keywords_biasing() {
            ProviderKind::OpenAiTranscribe
        } else {
            ProviderKind::OpenAiCompatible
        },
        label: provider.kind.label().into(),
        base_url: provider
            .resolved_base_url()
            .expect("OpenAI has a default URL"),
        model: provider.resolved_model(),
        api_key,
        bias_terms,
        cleanup_instruction: None,
        live_mode: TranscribeMode::Verbatim,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_models_use_their_own_multipart_contract() {
        let route = |model: Option<&str>| config(String::new(), model.map(str::to_owned), vec![]);
        assert_eq!(route(None).unwrap().kind, ProviderKind::OpenAiTranscribe);
        assert_eq!(
            route(Some("gpt-transcribe-2026-09-01")).unwrap().kind,
            ProviderKind::OpenAiTranscribe
        );
        let whisper = route(Some(" whisper-1 ")).unwrap();
        assert_eq!(whisper.kind, ProviderKind::OpenAiCompatible);
        assert_eq!(whisper.model, "whisper-1");
        assert!(route(Some("gpt-live-transcribe")).is_err());
    }
}
