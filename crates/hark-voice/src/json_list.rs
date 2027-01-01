//! Asking the text provider for one JSON object, shared by the calls that
//! review stored text (speaker names, misheard terms) and the one that edits a
//! selection. Never retried: the caller has an answer for "nothing came back".

use crate::error::error_for_chat_status;
use crate::error_for_transport;
use crate::openai_compatible::{chat_completions_url, retry_after_secs};
use crate::summary::{extract_json_object, SummaryConfig, SummaryError};
use reqwest::blocking::Client;
use serde::de::DeserializeOwned;
use std::time::Duration;

/// A chat request for one JSON object.
pub(crate) fn request(
    cfg: &SummaryConfig,
    system: &str,
    user: &str,
    max_tokens: u32,
) -> serde_json::Value {
    let mut body = serde_json::json!({
        "model": cfg.model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
        "max_completion_tokens": max_tokens,
        "response_format": {"type": "json_object"},
    });
    if let Some(t) = cfg.temperature {
        body["temperature"] = serde_json::json!(t);
    }
    if let Some(effort) = &cfg.reasoning_effort {
        body["reasoning_effort"] = serde_json::json!(effort);
    }
    body
}

/// Send `body` and return the answer's content. `what` names the request in
/// errors, which never carry any of its text.
pub(crate) fn ask(
    client: &Client,
    cfg: &SummaryConfig,
    body: &serde_json::Value,
    timeout_ms: u64,
    what: &str,
) -> Result<String, SummaryError> {
    let body = serde_json::to_vec(body).expect("request serialization cannot fail");
    let response = client
        .post(chat_completions_url(&cfg.base_url))
        .bearer_auth(&cfg.api_key)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .timeout(Duration::from_millis(timeout_ms))
        .body(body)
        .send()
        .map_err(|e| error_for_transport(&cfg.label, timeout_ms, &e))?;
    let status = response.status();
    let retry_after_s = retry_after_secs(response.headers());
    let text = response
        .text()
        .map_err(|e| error_for_transport(&cfg.label, timeout_ms, &e))?;
    if !status.is_success() {
        return Err(error_for_chat_status(
            &cfg.label,
            &cfg.model,
            status.as_u16(),
            retry_after_s,
            &text,
        ));
    }
    content_of(&text).ok_or_else(|| SummaryError::Provider {
        provider: cfg.label.clone(),
        detail: format!("empty {what} response"),
    })
}

/// The content of a chat-completions answer, even one cut off by the token
/// budget (its complete entries are still worth having). `None` for no content
/// at all, as a reasoning model gives when it spends the budget thinking.
fn content_of(body: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Response {
        #[serde(default)]
        choices: Vec<Choice>,
    }
    #[derive(serde::Deserialize)]
    struct Choice {
        message: Message,
    }
    #[derive(serde::Deserialize)]
    struct Message {
        content: Option<String>,
    }
    serde_json::from_str::<Response>(body)
        .ok()?
        .choices
        .into_iter()
        .next()?
        .message
        .content
        .filter(|c| !c.trim().is_empty())
}

/// The list under `key` in a raw, fenced or prose-wrapped object, or, when the
/// output was cut off, every complete entry before the cut. Entries of another
/// shape are dropped. Empty only when the provider said so: `None` when the
/// answer has no usable list, including one whose every entry was dropped.
pub(crate) fn parse<T: DeserializeOwned>(content: &str, key: &str) -> Option<Vec<T>> {
    let items = match extract_json_object(content) {
        Ok(json) => {
            let mut object: serde_json::Value = serde_json::from_str(json).ok()?;
            let serde_json::Value::Array(list) = object.get_mut(key)?.take() else {
                return None;
            };
            if list.is_empty() {
                return Some(Vec::new());
            }
            list.into_iter()
                .filter_map(|item| serde_json::from_value(item).ok())
                .collect()
        }
        Err(_) => salvage(content, key)?,
    };
    (!items.is_empty()).then_some(items)
}

/// The complete objects of a `"<key>": [...]` list that was cut off.
fn salvage<T: DeserializeOwned>(content: &str, key: &str) -> Option<Vec<T>> {
    let (_, list) = content.split_once(&format!("\"{key}\""))?;
    let mut rest = list
        .trim_start()
        .strip_prefix(':')?
        .trim_start()
        .strip_prefix('[')?
        .trim_start();
    let mut items = Vec::new();
    while rest.starts_with('{') {
        let Ok(object) = extract_json_object(rest) else {
            break;
        };
        if let Ok(item) = serde_json::from_str(object) {
            items.push(item);
        }
        let Some(next) = rest[object.len()..].trim_start().strip_prefix(',') else {
            break;
        };
        rest = next.trim_start();
    }
    Some(items)
}
