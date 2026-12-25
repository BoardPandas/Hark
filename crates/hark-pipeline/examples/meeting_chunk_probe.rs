//! Replay fixture clips of increasing length through the cloud adapter a
//! meeting's live transcript uses, and report which ones finalise.
//! Skip the probe when Meetings or its live transcript is off, or when
//! on-device transcription is Primary.
//!
//! Exists because meeting chunks (up to 30 s, replayed as one burst) stalled
//! where dictation replays (a few seconds) did not, and no offline harness can
//! show a server-side stall.
//!
//! ```sh
//! cargo run -p hark-pipeline --features live --example meeting_chunk_probe
//! ```
//!
//! Sends the fixture and configured spellbook terms to the provider from
//! `config.toml` using the app's keychain or environment override. Neither the
//! key nor any transcript text is printed: only lengths, timings and errors.
//! Knobs: `PROBE_SECONDS` (default "10,20,30"), `PROBE_RUNS` (default 2).

use hark_config::Settings;
use std::{error::Error, time::Instant};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn cloud_chunk_config(
    settings: &Settings,
    resolve: impl FnOnce(&str) -> Result<String, hark_keychain::KeyError>,
) -> Result<Option<hark_stt::ProviderConfig>, Box<dyn Error>> {
    // Match the coordinator's start and live_engine gates before consulting
    // credentials or collecting the spellbook for a cloud request.
    if !settings.meeting.enabled || !settings.meeting.live_transcript {
        println!("Skipping cloud probe because live meeting transcription is disabled.");
        return Ok(None);
    }
    if !settings.local_stt.mode.uses_cloud() {
        println!("Skipping cloud probe because meeting chunks are transcribed on device.");
        return Ok(None);
    }
    let key = resolve(settings.provider.kind.label())?;
    Ok(Some(hark_pipeline::meeting_chunk_config(settings, key)?))
}

fn main() -> Result<(), Box<dyn Error>> {
    let config = hark_config::default_config_path().expect("a per-user config directory");
    let settings = Settings::load(&config)?;
    let Some(cfg) = cloud_chunk_config(&settings, hark_keychain::resolve_key)? else {
        return Ok(());
    };
    let client = hark_stt::shared_client()?;
    let provider = hark_stt::build_meeting_chunks(&cfg, client)?;

    let fixture = format!(
        "{}/../hark-stt/fixtures/spike_clip.wav",
        env!("CARGO_MANIFEST_DIR")
    );
    let bytes = std::fs::read(&fixture).expect("spike_clip.wav exists");
    let clip = hark_stt::wav::parse_wav_16k_mono(&bytes)
        .expect("16 kHz mono fixture")
        .samples;
    let seconds: Vec<usize> = env("PROBE_SECONDS")
        .unwrap_or_else(|| "10,20,30".into())
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let runs: usize = env("PROBE_RUNS").and_then(|v| v.parse().ok()).unwrap_or(2);

    println!("model {} ({} bias terms)", cfg.model, cfg.bias_terms.len());
    for &secs in &seconds {
        let samples: Vec<f32> = clip.iter().copied().cycle().take(secs * 16_000).collect();
        let wav = hark_stt::wav::encode_wav_16k_mono(&samples);
        for run in 1..=runs {
            let started = Instant::now();
            let outcome = match provider.transcribe(&wav) {
                Ok(t) => format!("ok, {} chars", t.text.chars().count()),
                Err(e) => format!("FAILED: {e}"),
            };
            println!(
                "{secs:>3} s clip, run {run}: {outcome} in {} ms",
                started.elapsed().as_millis()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hark_config::{LocalMode, ProviderKind, SpellbookEntry};

    #[test]
    fn local_or_disabled_meetings_skip_even_key_resolution() {
        for (enabled, live_transcript, mode) in [
            (true, true, LocalMode::Primary),
            (true, false, LocalMode::Off),
            (true, false, LocalMode::Fallback),
            (false, true, LocalMode::Off),
        ] {
            let mut settings = Settings::default();
            settings.meeting.enabled = enabled;
            settings.meeting.live_transcript = live_transcript;
            settings.local_stt.mode = mode;
            settings
                .spellbook
                .entries
                .push(SpellbookEntry::new("fixture"));
            let cfg = cloud_chunk_config(&settings, |_| panic!("unexpected key lookup")).unwrap();
            assert!(cfg.is_none());
        }
    }

    #[test]
    fn cloud_and_fallback_use_the_meeting_batch_route() {
        for mode in [LocalMode::Off, LocalMode::Fallback] {
            let mut settings = Settings::default();
            settings.provider.kind = ProviderKind::Openai;
            settings.provider.live = true;
            settings.local_stt.mode = mode;
            let cfg = cloud_chunk_config(&settings, |label| {
                assert_eq!(label, "openai");
                Ok("fixture-key".into())
            })
            .unwrap()
            .unwrap();
            assert_eq!(cfg.kind, hark_stt::ProviderKind::OpenAiTranscribe);
            assert_eq!(cfg.model, "gpt-transcribe");
        }
    }
}
