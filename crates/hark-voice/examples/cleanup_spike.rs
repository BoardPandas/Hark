//! Cleanup model probe.
//!
//! For each candidate chat model whose provider key is configured via env
//! (`OPENAI_API_KEY`): rewrite fixture transcripts per voice
//! prompt, check Hark's rewrite guards, measure warm latency (N runs, p50/p95), report
//! token usage vs our derived `max_completion_tokens` (reasoning headroom),
//! and check the status and `{"error":...}` envelope for an invalid key
//! and unknown model, plus `is_timeout()`/`is_connect()`
//! classification on the buffered-JSON transport path.
//!
//! Knobs: `SPIKE_RUNS` (default 10), `SPIKE_DELAY_MS` between timed runs
//! (default 0), `SPIKE_SKIP_DRILLS=1`.
//!
//! Compare Hark's OpenAI preset with a pinned model, using the adapter's
//! prompt assembly and the same model-specific defaults as Settings.

use hark_config::{ProviderKind, VoiceProvider};
use hark_stt::metrics::{contains_term, LatencyTally};
use hark_stt::shared_client;
use hark_voice::openai_compatible::{
    build_request_body, chat_completions_url, max_completion_tokens, parse_response,
    retry_after_secs,
};
use hark_voice::{
    error_for_status, error_for_transport, over_expanded, present_terms, reads_as_reply,
    system_prompt, CleanupError, Voice, CLEANUP_TIMEOUT_MS,
};
use reqwest::blocking::Client;
use std::time::{Duration, Instant};

/// Spellbook-ish protected terms; both appear in the long fixture.
const PROTECTED_TERMS: [&str; 2] = ["Hark", "Levenshtein"];

/// Below the default word gate (5) in production, but the spike rewrites it
/// anyway to see model behavior on trivial input.
const FIXTURE_SHORT: &str = "um okay send it";
const FIXTURE_MEDIUM: &str = "so um I think we should uh we should probably move the the \
    release to Friday you know because because the installer tests are still uh still flaky";
const FIXTURE_LONG: &str = "okay so um the way the way hark handles spellbook correction \
    is is basically a two pass thing right um first we run the the phonetic pass which uses \
    uh levenshtein distance on the on the phonetic codes and then um if the if the model \
    still mangles a term after cleanup we we just run the same pass again on the on the way \
    out um which sounds expensive but it's it's microseconds so so it's basically free \
    compared to the the network round trip you know";

/// One candidate model arm: provider endpoint + per-arm preset params.
struct ModelArm {
    provider: &'static str,
    base_url: String,
    model: String,
    temperature: Option<f32>,
    reasoning_effort: Option<String>,
    api_key: String,
}

/// Collects every printed line and guarantees no configured API key ever
/// appears in the report (same discipline as transcribe_spike).
struct Report {
    keys: Vec<String>,
}

impl Report {
    fn say(&self, line: impl AsRef<str>) {
        let line = line.as_ref();
        for key in &self.keys {
            assert!(
                !key.is_empty() && !line.contains(key.as_str()),
                "SPIKE BUG: an API key almost reached the report; line suppressed"
            );
        }
        println!("{line}");
    }
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn model_arms(key: &str) -> [ModelArm; 2] {
    let preset = VoiceProvider {
        kind: ProviderKind::Openai,
        base_url: None,
        model: None,
        temperature: None,
        reasoning_effort: None,
        key_account: None,
    };
    let comparison = VoiceProvider {
        model: Some("gpt-4.1-mini".into()),
        temperature: Some(0.2),
        ..preset.clone()
    };
    [preset, comparison].map(|p| ModelArm {
        provider: p.kind.label(),
        base_url: p.resolved_base_url().expect("OpenAI has a default URL"),
        model: p.resolved_model(),
        temperature: p.resolved_temperature(),
        reasoning_effort: p.resolved_reasoning_effort(),
        api_key: key.to_owned(),
    })
}

/// Per-request prompt via the library assembly (the exact code path the
/// adapter uses), with the spike's protected terms subset to the text.
fn spike_prompt(voice: Voice, text: &str) -> String {
    let terms: Vec<String> = PROTECTED_TERMS.iter().map(|s| s.to_string()).collect();
    let present = present_terms(text, &terms);
    system_prompt(voice, "", &present).expect("spike never runs verbatim")
}

struct HttpOutcome {
    status: u16,
    body: String,
    retry_after_s: Option<u64>,
    request_ms: u128,
}

/// One buffered-JSON POST with the production per-request timeout. Transport
/// errors come back raw so drills can inspect `is_timeout()`/`is_connect()`.
fn post_chat(
    client: &Client,
    url: &str,
    api_key: &str,
    body: Vec<u8>,
) -> Result<HttpOutcome, reqwest::Error> {
    let started = Instant::now();
    let response = client
        .post(url)
        .bearer_auth(api_key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .timeout(Duration::from_millis(CLEANUP_TIMEOUT_MS))
        .body(body)
        .send()?;
    let status = response.status().as_u16();
    let retry_after_s = retry_after_secs(response.headers());
    let body = response.text()?;
    Ok(HttpOutcome {
        status,
        body,
        retry_after_s,
        request_ms: started.elapsed().as_millis(),
    })
}

fn request_body(arm: &ModelArm, voice: Voice, text: &str) -> Vec<u8> {
    build_request_body(
        &arm.model,
        &spike_prompt(voice, text),
        text,
        arm.temperature,
        arm.reasoning_effort.as_deref(),
    )
}

/// Full request -> parsed text, mapped through the production error taxonomy.
fn clean_once(
    client: &Client,
    arm: &ModelArm,
    voice: Voice,
    text: &str,
) -> Result<(String, HttpOutcome), CleanupError> {
    let outcome = post_chat(
        client,
        &chat_completions_url(&arm.base_url),
        &arm.api_key,
        request_body(arm, voice, text),
    )
    .map_err(|e| error_for_transport(arm.provider, CLEANUP_TIMEOUT_MS, &e))?;
    if !(200..300).contains(&outcome.status) {
        return Err(error_for_status(
            arm.provider,
            outcome.status,
            outcome.retry_after_s,
            &outcome.body,
        ));
    }
    let cleaned = parse_response(arm.provider, &outcome.body)?;
    Ok((cleaned, outcome))
}

/// Token accounting from the raw body for the reasoning-headroom check.
fn usage_summary(body: &str, cap_sent: u32) -> String {
    let v: serde_json::Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => return "usage: unparseable".into(),
    };
    let count = |field: &serde_json::Value| {
        field
            .as_u64()
            .map_or_else(|| "-".to_string(), |n| n.to_string())
    };
    let reason = v["choices"][0]["finish_reason"]
        .as_str()
        .filter(|label| {
            matches!(
                *label,
                "stop" | "length" | "content_filter" | "tool_calls" | "function_call"
            )
        })
        .unwrap_or("unknown");
    format!(
        "cap {cap_sent}, completion_tokens {}, reasoning_tokens {}, finish_reason {}",
        count(&v["usage"]["completion_tokens"]),
        count(&v["usage"]["completion_tokens_details"]["reasoning_tokens"]),
        reason
    )
}

fn main() {
    let Some(key) = env_nonempty("OPENAI_API_KEY") else {
        println!("provider openai: skipped (no OPENAI_API_KEY set)");
        return;
    };
    let arms = model_arms(key.trim());
    let report = Report {
        keys: arms.iter().map(|a| a.api_key.clone()).collect(),
    };
    let r = &report;

    r.say("=== Hark cleanup model probe ===");

    let client = shared_client().expect("client builds");
    let runs: usize = env_nonempty("SPIKE_RUNS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let delay_ms: u64 = env_nonempty("SPIKE_DELAY_MS")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    // --- rewrite guards per voice + reasoning headroom ---
    let max_ratio = hark_config::Voice::default().max_expansion_ratio;
    let fixtures = [
        ("short", FIXTURE_SHORT),
        ("medium", FIXTURE_MEDIUM),
        ("long", FIXTURE_LONG),
    ];
    for arm in &arms {
        r.say(format!(
            "\n--- {}/{} (temperature {:?}, reasoning_effort {:?}) ---",
            arm.provider, arm.model, arm.temperature, arm.reasoning_effort
        ));
        // Clean on every fixture; register voices on medium only.
        let quality_calls: Vec<(Voice, &str, &str)> = fixtures
            .iter()
            .map(|(name, text)| (Voice::Clean, *name, *text))
            .chain([
                (Voice::Professional, "medium", FIXTURE_MEDIUM),
                (Voice::Casual, "medium", FIXTURE_MEDIUM),
            ])
            .collect();
        for (voice, fixture_name, text) in quality_calls {
            let cap = max_completion_tokens(text);
            let vname = voice.name();
            match clean_once(&client, arm, voice, text) {
                Ok((cleaned, outcome)) => {
                    r.say(format!(
                        "[{vname}/{fixture_name}] {} ms ({}), {} words, over-expanded: {}, reads as reply: {}",
                        outcome.request_ms,
                        usage_summary(&outcome.body, cap),
                        cleaned.split_whitespace().count(),
                        over_expanded(text, &cleaned, max_ratio),
                        reads_as_reply(text, &cleaned),
                    ));
                    if fixture_name == "long" {
                        let intact = PROTECTED_TERMS.iter().all(|t| contains_term(&cleaned, t));
                        r.say(format!("  protected terms intact: {intact}"));
                    }
                }
                Err(e) => r.say(format!("[{vname}/{fixture_name}] FAILED: {e}")),
            }
        }
    }

    // --- latency: N warm runs of clean/medium per arm ---
    r.say(format!(
        "\n--- latency (N={runs} warm runs of clean/medium, {delay_ms} ms inter-run delay) ---"
    ));
    r.say(format!(
        "{:<32} {:>7} {:>7} {:>7} {:>7} {:>6}",
        "provider/model", "p50", "p95", "min", "max", "errors"
    ));
    let mut measured: Vec<(String, LatencyTally)> = Vec::new();
    for arm in &arms {
        let name = format!("{}/{}", arm.provider, arm.model);
        let mut tally = LatencyTally::default();
        let mut errors = 0usize;
        for _ in 0..runs {
            match clean_once(&client, arm, Voice::Clean, FIXTURE_MEDIUM) {
                Ok((_, outcome)) => tally.record(outcome.request_ms),
                Err(e) => {
                    errors += 1;
                    r.say(format!("{name}: run error: {e}"));
                    if let CleanupError::RateLimited { retry_after_s, .. } = e {
                        std::thread::sleep(Duration::from_secs(retry_after_s.unwrap_or(2)));
                    }
                }
            }
            if delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
        }
        let fmt = |v: Option<u128>| v.map_or("-".to_string(), |ms| ms.to_string());
        r.say(format!(
            "{:<32} {:>7} {:>7} {:>7} {:>7} {:>6}",
            name,
            fmt(tally.p50()),
            fmt(tally.p95()),
            fmt(tally.min()),
            fmt(tally.max()),
            errors
        ));
        if tally.n() > 0 {
            measured.push((name, tally));
        }
    }

    // --- verification drills ---
    if env_nonempty("SPIKE_SKIP_DRILLS").is_none() {
        r.say("\n--- verification drills ---");

        // A bad model can produce a 404 or another status. Record what
        // actually happened and check the envelope without printing its body.
        let template = &arms[0];
        for (what, model, key) in [
            ("bad key", template.model.as_str(), "sk-invalid-spike-drill"),
            ("bad model", "hark-no-such-model", template.api_key.as_str()),
        ] {
            let body = build_request_body(model, "sys", "hi", None, None);
            match post_chat(
                &client,
                &chat_completions_url(&template.base_url),
                key,
                body,
            ) {
                Ok(o) => r.say(format!(
                    "  {what} -> {}",
                    drill_summary(template.provider, &o)
                )),
                Err(e) => r.say(format!(
                    "  {what} transport error: {}",
                    error_for_transport(template.provider, CLEANUP_TIMEOUT_MS, &e)
                )),
            }
        }

        // The buffered JSON path must preserve timeout and connect errors.
        for (what, base_url) in [
            ("unreachable DNS", "https://api.hark-spike.invalid/v1"),
            ("non-routable IP", "https://10.255.255.1/v1"),
        ] {
            let body = build_request_body("drill", "sys", "hi", None, None);
            let started = Instant::now();
            match post_chat(&client, &chat_completions_url(base_url), "drill-key", body) {
                Ok(o) => r.say(format!("  {what}: UNEXPECTED HTTP {}", o.status)),
                Err(e) => {
                    let mapped = error_for_transport("drill", CLEANUP_TIMEOUT_MS, &e);
                    r.say(format!(
                        "  {what}: is_timeout={} is_connect={} -> {} in {} ms",
                        e.is_timeout(),
                        e.is_connect(),
                        variant(&mapped),
                        started.elapsed().as_millis()
                    ));
                }
            }
        }
    } else {
        r.say("\n--- verification drills skipped (SPIKE_SKIP_DRILLS set) ---");
    }

    // --- verdict ---
    r.say("\n=== verdict ===");
    measured.sort_by_key(|(_, t)| t.p95().unwrap_or(u128::MAX));
    match measured.first() {
        Some((name, tally)) => r.say(format!(
            "fastest arm: {name} (p95 = {} ms over {} runs); pick the default on quality + latency together, not latency alone.",
            tally.p95().unwrap_or(u128::MAX),
            tally.n()
        )),
        None => r.say("no successful timed runs, check SPIKE_RUNS and the reported errors."),
    }
    r.say("key-leak self-check: OK (no configured key appeared in any report line)");
}

fn drill_summary(provider: &str, outcome: &HttpOutcome) -> String {
    let status = outcome.status;
    if (200..300).contains(&status) {
        return format!("HTTP {status} (unexpected success)");
    }
    let mapped = error_for_status(provider, status, outcome.retry_after_s, &outcome.body);
    let envelope = serde_json::from_str::<serde_json::Value>(&outcome.body)
        .is_ok_and(|body| body["error"].is_object());
    format!(
        "HTTP {status} -> {}, error object: {envelope}",
        variant(&mapped)
    )
}

fn variant(e: &CleanupError) -> &'static str {
    match e {
        CleanupError::Http { .. } => "Http",
        CleanupError::Auth { .. } => "Auth",
        CleanupError::RateLimited { .. } => "RateLimited",
        CleanupError::Timeout { .. } => "Timeout",
        CleanupError::Provider { .. } => "Provider",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_compare_the_shipped_preset_and_a_pinned_model() {
        let [preset, comparison] = model_arms("").map(|arm| {
            serde_json::from_slice::<serde_json::Value>(&request_body(
                &arm,
                Voice::Clean,
                FIXTURE_SHORT,
            ))
            .unwrap()
        });
        assert_eq!(preset["model"], "gpt-6-luna");
        assert_eq!(preset["reasoning_effort"], "none");
        assert!(preset.get("temperature").is_none());
        assert_eq!(comparison["model"], "gpt-4.1-mini");
        assert!(comparison.get("reasoning_effort").is_none());
        assert_eq!(comparison["temperature"], 0.2);
    }

    #[test]
    fn drills_report_observed_status_and_structure_without_echoing_the_body() {
        let summary = |status| {
            drill_summary(
                "openai",
                &HttpOutcome {
                    status,
                    body: r#"{"error":{"message":"private"}}"#.into(),
                    request_ms: 0,
                    retry_after_s: None,
                },
            )
        };
        assert_eq!(summary(401), "HTTP 401 -> Auth, error object: true");
        assert_eq!(summary(404), "HTTP 404 -> Provider, error object: true");
        assert_eq!(summary(200), "HTTP 200 (unexpected success)");
    }

    #[test]
    fn usage_is_limited_to_counts_and_known_finish_reasons() {
        let body = r#"{"usage":{"completion_tokens":18,"completion_tokens_details":{"reasoning_tokens":"private"}},"choices":[{"finish_reason":"private"}]}"#;
        assert_eq!(
            usage_summary(body, 300),
            "cap 300, completion_tokens 18, reasoning_tokens -, finish_reason unknown"
        );
    }
}
