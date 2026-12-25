use thiserror::Error;

/// Errors shared by cleanup, notes and speaker naming. Every variant is safe
/// to log: none carries an API key, an Authorization header, a prompt, or
/// transcript text. Mirrors `SttError`'s taxonomy deliberately; a shared error
/// crate between hark-stt and hark-voice is conscious non-work (two small
/// parallel enums beat a premature abstraction).
#[derive(Debug, Error)]
pub enum CleanupError {
    /// Transport-level failure: DNS, connect refused, TLS, broken pipe.
    /// Distinguished from `Timeout` so logs name the failure class; the
    /// pipeline treats every cleanup error the same (fail-open, no retry).
    #[error("http error ({provider}): {detail}")]
    Http { provider: String, detail: String },

    /// 401/403 from the provider. The message never echoes the key.
    ///
    /// Only 401 suggests checking the key. A 403 usually indicates quota or
    /// project access. The caller identifies the operation in the UI.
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

    /// The per-request cleanup timeout elapsed.
    #[error("request to {provider} timed out after {configured_ms} ms")]
    Timeout {
        provider: String,
        configured_ms: u64,
    },

    /// Provider returned a non-success status, an unparseable body, or empty
    /// content. `detail` contains only status/category and structural diagnostics.
    #[error("provider error ({provider}): {detail}")]
    Provider { provider: String, detail: String },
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

/// The tail of an auth error message: the provider's own reason code when it
/// gave one, and the key hint only for a 401, where it is the likely cause.
fn detail_suffix(status: &u16, detail: &str) -> String {
    if !detail.is_empty() {
        return format!(": {detail}");
    }
    if *status == 401 {
        return ": check your API key".to_string();
    }
    String::new()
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
/// shown to the user. OpenAI-shaped errors carry `error.code` and `error.type`.
/// Google can pair a numeric code with `error.status`. Only known slugs like
/// `invalid_api_key` are accepted. Unknown values can also carry secrets.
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

/// Map a non-success HTTP status to the error taxonomy. Pure so the mapping is
/// unit-testable without a network.
pub fn error_for_status(
    provider: &str,
    status: u16,
    retry_after_s: Option<u64>,
    body: &str,
) -> CleanupError {
    match status {
        401 | 403 => CleanupError::Auth {
            provider: provider.to_string(),
            status,
            detail: auth_reason(body),
        },
        429 => CleanupError::RateLimited {
            provider: provider.to_string(),
            retry_after_s,
        },
        _ => CleanupError::Provider {
            provider: provider.to_string(),
            detail: format!("HTTP {status}"),
        },
    }
}

/// Some custom servers choose a model for an empty ID. If one rejects
/// the request, flag the unset model without exposing its response.
pub(crate) fn error_for_chat_status(
    provider: &str,
    model: &str,
    status: u16,
    retry_after_s: Option<u64>,
    body: &str,
) -> CleanupError {
    if matches!(status, 400 | 422) && model.trim().is_empty() {
        return CleanupError::Provider {
            provider: provider.to_owned(),
            detail: format!(
                "HTTP {status}. No chat model was set. This endpoint may require a model ID."
            ),
        };
    }
    error_for_status(provider, status, retry_after_s, body)
}

/// Map a `reqwest` transport error to safe categories; its Display can expose
/// credentials or user content in the URL. The CP0 spike verifies that buffered JSON bodies
/// keep `is_timeout()`/`is_connect()` classifiable (the multipart masking bug,
/// LL-G HIGH, must not reproduce here).
pub fn error_for_transport(
    provider: &str,
    configured_ms: u64,
    err: &reqwest::Error,
) -> CleanupError {
    if err.is_timeout() {
        // A timeout during connect hit the (shorter) connect bound of the
        // shared client, not the per-request bound the caller passes in.
        let configured_ms = if err.is_connect() {
            crate::CONNECT_TIMEOUT_MS
        } else {
            configured_ms
        };
        CleanupError::Timeout {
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
        CleanupError::Http {
            provider: provider.to_string(),
            detail: kind.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_chat_errors_do_not_identify_a_notes_failure_as_cleanup() {
        let auth = error_for_chat_status("test", "model", 401, None, "{}").to_string();
        assert!(auth.contains("HTTP 401") && auth.contains("API key"));
        assert!(!auth.contains("cleanup"));
        let body = r#"{"choices":[{"message":{"content":"PRIVATE"},"finish_reason":"length"}]}"#;
        let incomplete = crate::openai_compatible::parse_response("test", body)
            .unwrap_err()
            .to_string();
        assert!(incomplete.contains("length"));
        assert!(!incomplete.contains("cleanup") && !incomplete.contains("PRIVATE"));
    }

    #[test]
    fn rate_limit_notice_only_gives_a_delay_when_available() {
        for (delay, expected) in [
            (None, "rate limited by test"),
            (Some(1), "rate limited by test. Try again in 1 second"),
            (Some(7), "rate limited by test. Try again in 7 seconds"),
        ] {
            assert_eq!(
                error_for_status("test", 429, delay, "{}").to_string(),
                expected
            );
        }
    }

    #[test]
    fn google_status_is_an_allowlisted_fallback_only() {
        for (code, status) in [(401, "UNAUTHENTICATED"), (403, "PERMISSION_DENIED")] {
            let body = serde_json::json!({"error":{
                "code": code, "status": status, "message": "PRIVATE"
            }});
            let error = error_for_status("gemini", code, None, &body.to_string());
            assert!(error.to_string().contains(status));
            assert!(!format!("{error} {error:?}").contains("PRIVATE"));
        }
        let bad = r#"{"error":{"code":403,"status":"PERMISSION_DENIED_PRIVATE"}}"#;
        let error = error_for_status("gemini", 403, None, bad);
        assert!(!format!("{error} {error:?}").contains("PRIVATE"));
        let both = r#"{"error":{"code":"invalid_api_key","status":"UNAUTHENTICATED"}}"#;
        let error = error_for_status("test", 401, None, both);
        assert!(matches!(error, CleanupError::Auth { detail, .. } if detail == "invalid_api_key"));
    }

    #[test]
    fn model_hint_only_for_invalid_requests_with_no_model() {
        for status in [400, 422] {
            let error = error_for_chat_status("test", "", status, None, "PRIVATE");
            assert!(error.to_string().contains("model ID"));
            assert!(!error.to_string().contains("PRIVATE"));
            let pinned = error_for_chat_status("test", "pin", status, None, "PRIVATE");
            assert!(!pinned.to_string().contains("model ID"));
        }
        assert!(matches!(
            error_for_chat_status("test", "", 401, None, "PRIVATE"),
            CleanupError::Auth { .. }
        ));
    }
}
