use thiserror::Error;

/// Errors surfaced by the cloud STT adapters. Every variant is safe to log:
/// no variant ever carries an API key, an Authorization header, or audio bytes.
#[derive(Debug, Error)]
pub enum SttError {
    /// Transport-level failure: DNS, connect refused, TLS, broken pipe.
    /// Distinguished from `Timeout` so the pipeline can pick a retry policy.
    #[error("http error ({provider}): {detail}")]
    Http { provider: String, detail: String },

    /// 401/403 from the provider. The message never echoes the key.
    ///
    /// Carries the status and the provider's own explanation because the two
    /// codes mean different things: 401 really is "this key is not valid",
    /// while 403 is usually quota, project model access, or an org policy --
    /// telling someone to check a key that is perfectly good sends them to
    /// the one place the answer is not.
    #[error("authentication rejected by {provider} (HTTP {status}){}", detail_suffix(.status, .detail))]
    Auth {
        provider: String,
        status: u16,
        detail: String,
    },

    /// 429 from the provider. `retry_after_s` comes from the Retry-After
    /// header when present.
    #[error("rate limited by {provider}{}", retry_hint(*.retry_after_s))]
    RateLimited {
        provider: String,
        retry_after_s: Option<u64>,
    },

    /// The configured total request timeout elapsed.
    #[error("request to {provider} timed out after {configured_ms} ms")]
    Timeout {
        provider: String,
        configured_ms: u64,
    },

    /// A streaming session took all the audio and then never finished the
    /// turn: the provider went quiet, or kept sending partials, without a
    /// final transcript. Distinct from `Timeout` because waiting and asking
    /// again does not fix it: across 1 515 stalled meeting chunks in one
    /// user's log (2026-10), the identical retry stalled again 85% of the time.
    #[error(
        "{provider} received the audio but never finished the transcript (waited {waited_ms} ms)"
    )]
    Stalled { provider: String, waited_ms: u64 },

    /// The audio handed to an adapter (or the fixture) is not usable.
    #[error("bad audio: {0}")]
    BadAudio(String),

    /// Provider returned a non-success status or an unparseable body.
    /// `detail` contains only status/category and structural diagnostics.
    #[error("provider error ({provider}): {detail}")]
    Provider { provider: String, detail: String },
}

/// The tail of an auth error message: the provider's own reason code when it
/// gave one, and the key hint only for a 401, where it is the likely cause.
fn detail_suffix(status: &u16, detail: &str) -> String {
    match (*status, detail) {
        (401, "") => ": check your API key".to_string(),
        (401, reason) => format!(": check your API key ({reason})"),
        (_, "") => String::new(),
        (_, reason) => format!(": {reason}"),
    }
}

fn retry_hint(seconds: Option<u64>) -> String {
    match seconds {
        Some(1) => ". Try again in 1 second".into(),
        Some(n) => format!(". Try again in {n} seconds"),
        None => String::new(),
    }
}

/// The provider's own machine-readable reason for a 401/403, and nothing else.
///
/// Deliberately NOT the response body. A provider's auth error frequently
/// quotes the key back ("Incorrect API key provided: sk-..."), so echoing the
/// body would put the secret in a log line via the one error guaranteed to be
/// shown to the user. OpenAI-shaped errors carry `error.code` and `error.type`
/// -- only known slugs like `invalid_api_key`, `insufficient_quota`, and
/// `model_not_found` are accepted. Unknown values can also carry secrets.
fn auth_reason(body: &str) -> String {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return String::new();
    };
    let err = v.get("error").unwrap_or(&v);
    for field in ["code", "type", "status"] {
        if let Some(slug) = err.get(field).and_then(|s| s.as_str()) {
            let slug = slug.trim();
            if matches!(
                slug,
                "invalid_api_key"
                    | "insufficient_quota"
                    | "model_not_found"
                    | "authentication_error"
                    | "permission_denied"
                    | "permission_error"
                    | "invalid_request_error"
                    | "account_deactivated"
                    | "organization_deactivated"
                    | "access_denied"
                    | "UNAUTHENTICATED"
                    | "PERMISSION_DENIED"
            ) {
                return slug.to_string();
            }
        }
    }
    String::new()
}

/// Once the provider has answered, an incomplete error body must never
/// reclassify its refusal as a network fault and trigger another upload.
/// Only authentication diagnostics need the body, and only as a hint.
pub(crate) fn checked_response(
    provider: &str,
    response: reqwest::blocking::Response,
) -> Result<reqwest::blocking::Response, SttError> {
    use std::io::Read;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let retry_after_s = crate::openai_compatible::retry_after_secs(response.headers());
    let mut body = String::new();
    if matches!(status.as_u16(), 401 | 403)
        && response.take(64 * 1024).read_to_string(&mut body).is_err()
    {
        body.clear();
    }
    Err(error_for_status(
        provider,
        status.as_u16(),
        retry_after_s,
        &body,
    ))
}

/// Serde's Display can quote an invalid string value. Only its structural
/// category and numeric location are safe to include in diagnostics.
pub(crate) fn json_error_detail(context: &str, error: &serde_json::Error) -> String {
    format!(
        "{context} (JSON {:?} at line {}, column {})",
        error.classify(),
        error.line(),
        error.column()
    )
}

/// Map a non-success HTTP status to the error taxonomy. Pure so the mapping is
/// unit-testable without a network.
pub fn error_for_status(
    provider: &str,
    status: u16,
    retry_after_s: Option<u64>,
    body: &str,
) -> SttError {
    match status {
        401 | 403 => SttError::Auth {
            provider: provider.to_string(),
            status,
            detail: auth_reason(body),
        },
        429 => SttError::RateLimited {
            provider: provider.to_string(),
            retry_after_s,
        },
        _ => SttError::Provider {
            provider: provider.to_string(),
            detail: format!("HTTP {status}"),
        },
    }
}

/// Map a `reqwest` transport error to the taxonomy. Timeouts are split out
/// because they are the pipeline's only retry-once candidate. Never format
/// the error itself: URLs can contain credentials or spellbook query terms.
pub fn error_for_transport(provider: &str, configured_ms: u64, err: &reqwest::Error) -> SttError {
    if err.is_timeout() {
        // A timeout during connect hit the (shorter) connect bound, not the
        // total request bound the caller passes in.
        let configured_ms = if err.is_connect() {
            crate::CONNECT_TIMEOUT_MS
        } else {
            configured_ms
        };
        SttError::Timeout {
            provider: provider.to_string(),
            configured_ms,
        }
    } else {
        let kind = if err.is_connect() {
            "connect failed (no network, DNS, or provider down)"
        } else if err.is_builder() {
            "request configuration is invalid"
        } else if err.is_body() {
            "request or response body transfer failed"
        } else if err.is_decode() {
            "response decoding failed"
        } else if err.is_redirect() {
            "redirect failed"
        } else {
            "request transport failed"
        };
        SttError::Http {
            provider: provider.to_string(),
            detail: kind.to_string(),
        }
    }
}
