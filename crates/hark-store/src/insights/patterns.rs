//! Explicitly requested local analysis; no derived words are persisted.

use super::{InsightsRequest, PhraseCount, VoicePatterns};
use crate::crypto::{self, StoreCipher};
use crate::StoreError;
use rusqlite::{params, Connection};
use std::collections::HashMap;

const MAX_ENTRIES: usize = 5_000;
const MAX_TOKENS: usize = 200_000;
const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "been", "but", "by", "can", "do", "for", "from",
    "had", "has", "have", "he", "her", "his", "i", "i'm", "if", "in", "is", "it", "it's", "its",
    "me", "my", "not", "of", "on", "or", "our", "she", "so", "that", "the", "their", "them",
    "there", "they", "this", "to", "was", "we", "were", "will", "with", "would", "you", "your",
];

pub(super) fn analyze(
    conn: &Connection,
    cipher: &StoreCipher,
    start_ms: i64,
    request: &InsightsRequest,
) -> Result<VoicePatterns, StoreError> {
    // Undelivered rows are not dictations the user completed; the analysis
    // matches the lifetime counters, which skip them too.
    let matching_dictations = conn.query_row(
        "SELECT COUNT(*) FROM entries WHERE ts_ms >= ?1 AND ts_ms <= ?2 AND delivered = 1",
        params![start_ms, request.now_ms],
        |r| r.get::<_, i64>(0),
    )?;
    let mut query = conn.prepare(
        "SELECT invocation IS NOT NULL, raw_text, final_text \
         FROM entries WHERE ts_ms >= ?1 AND ts_ms <= ?2 AND delivered = 1 \
         ORDER BY ts_ms DESC, id DESC LIMIT ?3",
    )?;
    let mut rows = query.query(params![start_ms, request.now_ms, MAX_ENTRIES as i64])?;
    let mut words = HashMap::<String, i64>::new();
    let mut phrases = HashMap::<String, i64>::new();
    let mut sampled_dictations = 0;
    let mut token_count = 0;
    let mut truncated = matching_dictations > MAX_ENTRIES as i64;
    while let Some(row) = rows.next()? {
        let is_invocation: bool = row.get(0)?;
        let text = if is_invocation {
            cipher.decrypt(&row.get::<_, String>(1)?, crypto::AAD_ENTRIES_RAW)?
        } else {
            cipher.decrypt(&row.get::<_, String>(2)?, crypto::AAD_ENTRIES_FINAL)?
        };
        let remaining = MAX_TOKENS - token_count;
        // One extra token detects truncation without tokenizing the rest of a long dictation.
        let mut tokens: Vec<String> = text
            .split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '‘' | '’'))
            .map(|part| part.trim_matches(['\'', '‘', '’']))
            .filter(|part| !part.is_empty())
            .take(remaining + 1)
            .map(|part| part.to_lowercase().replace(['‘', '’'], "'"))
            .collect();
        if tokens.len() > remaining {
            tokens.truncate(remaining);
            truncated = true;
        }
        token_count += tokens.len();
        sampled_dictations += 1;
        for word in &tokens {
            if word.chars().count() > 1 && !STOP_WORDS.contains(&word.as_str()) {
                *words.entry(word.clone()).or_default() += 1;
            }
        }
        for size in [2, 3] {
            for phrase in tokens.windows(size) {
                if phrase
                    .iter()
                    .any(|word| !STOP_WORDS.contains(&word.as_str()))
                {
                    *phrases.entry(phrase.join(" ")).or_default() += 1;
                }
            }
        }
        if token_count == MAX_TOKENS {
            truncated |= sampled_dictations < matching_dictations;
            break;
        }
    }
    Ok(VoicePatterns {
        words: top(words, 1),
        phrases: top(phrases, 2),
        sampled_dictations,
        matching_dictations,
        truncated,
    })
}

fn top(values: HashMap<String, i64>, minimum: i64) -> Vec<PhraseCount> {
    let mut values: Vec<_> = values
        .into_iter()
        .filter(|(_, count)| *count >= minimum)
        .map(|(text, count)| PhraseCount { text, count })
        .collect();
    values.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.text.cmp(&b.text)));
    values.truncate(8);
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NewDictation, Store};

    #[test]
    fn quoted_words_and_phrases_merge_but_contractions_stay_whole() {
        let mut store = Store::open_in_memory().expect("store");
        let request = InsightsRequest {
            days: 1,
            now_ms: 1_800_000_000_000,
            time_zone: jiff::tz::TimeZone::UTC,
            analyze_text: true,
        };
        let text = "Press 'save' then don't. Press ‘Save’ then don’t. Press '' save then don't.";
        let entry = NewDictation {
            ts_ms: request.now_ms,
            raw_text: text.into(),
            final_text: text.into(),
            voice: "verbatim".into(),
            stt_provider: "local".into(),
            stt_model: "test".into(),
            cleanup_model: None,
            invocation: None,
            audio_ms: 1_000,
            stt_ms: 100,
            cleanup_ms: None,
            total_ms: 100,
            spellbook_replacements: Some(0),
            foreground_app: None,
            delivered: true,
        };
        store.record(&entry, true).expect("record");
        let patterns = store
            .insights(&request)
            .expect("insights")
            .patterns
            .expect("opt-in");
        let counts = |items: &[PhraseCount], text: &str| {
            items.iter().find(|p| p.text == text).map(|p| p.count)
        };
        assert_eq!(counts(&patterns.words, "save"), Some(3));
        assert_eq!(counts(&patterns.words, "don't"), Some(3));
        assert_eq!(counts(&patterns.phrases, "press save"), Some(3));
        assert_eq!(counts(&patterns.phrases, "save then don't"), Some(3));
    }
}
