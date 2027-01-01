//! Looking through dictation history for words the speech provider got wrong.
//! Opt-in (`[history] suggest_terms`), because it is the one thing that sends
//! stored history to a provider.
//!
//! The storage worker reads the dictations and stores the result; the request
//! runs on its own thread, which holds no storage sender, so quitting never
//! waits for it. Logs carry counts, never a word of what was said.

use crate::storage::suggestions::{SuggestionCmd, Unread};
use crate::storage::{StorageCmd, StorageHandle};
use hark_config::Settings;
use hark_spellbook::Route;
use hark_store::{NewSuggestion, Store, StoreError};
use hark_voice::MisheardPair;
use std::sync::mpsc::{self, Receiver, TryRecvError};

const DAY_MS: i64 = 86_400_000;
/// Fewer new dictations than this are not worth an unattended request.
const MIN_NEW: u64 = 20;
/// A longer "term" is a rewritten sentence, not a name.
const MAX_TERM_CHARS: usize = 60;
const MAX_TERM_WORDS: usize = 5;

enum Outcome {
    Checked {
        found: Vec<NewSuggestion>,
        through_ms: i64,
    },
    NothingNew,
    Failed(String),
}

/// What the last check came to, when the page should say something about it.
pub enum Notice {
    NothingNew,
    Failed(String),
}

#[derive(Default)]
pub struct Check {
    running: Option<Receiver<Outcome>>,
    notice: Option<Notice>,
    /// The history generation last weighed up, so an idle window does no work.
    weighed: Option<u64>,
    /// An unattended check that failed waits a day, like one that worked.
    retry_at_ms: i64,
}

impl Check {
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// Collect a finished check, and start one when it is due. Called from
    /// `App::logic`, so it works while the window is hidden. `idle` is false
    /// while a dictation is under way.
    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        settings: &Settings,
        storage: Option<&StorageHandle>,
        idle: bool,
    ) {
        let (Some(storage), true) = (storage, settings.history.suggests_terms()) else {
            // Turned off: whatever is still on its way is not wanted.
            *self = Self::default();
            return;
        };
        self.collect(storage);
        let generation = storage.dictation_generation();
        if !idle || self.is_running() || self.weighed == Some(generation) {
            return;
        }
        self.weighed = Some(generation);
        let now = now_ms();
        match due(storage.reader(), now) {
            Ok(true) if now >= self.retry_at_ms => self.start(ctx, settings, storage),
            Ok(_) => {}
            Err(e) => log::warn!("spellbook suggestions: history not readable: {e}"),
        }
    }

    fn collect(&mut self, storage: &StorageHandle) {
        let Some(running) = &self.running else {
            return;
        };
        let outcome = match running.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Outcome::Failed("The check stopped early.".into()),
        };
        self.running = None;
        self.notice = match outcome {
            Outcome::Checked { found, through_ms } => {
                storage.send(StorageCmd::Suggestions(SuggestionCmd::Save {
                    found,
                    through_ms,
                }));
                None
            }
            Outcome::NothingNew => Some(Notice::NothingNew),
            Outcome::Failed(detail) => {
                self.retry_at_ms = now_ms().saturating_add(DAY_MS);
                Some(Notice::Failed(detail))
            }
        };
    }

    pub fn start(&mut self, ctx: &egui::Context, settings: &Settings, storage: &StorageHandle) {
        if self.is_running() {
            return;
        }
        self.notice = None;
        let (reply, unread) = mpsc::channel();
        storage.send(StorageCmd::Suggestions(SuggestionCmd::Read { reply }));
        let (tx, rx) = mpsc::channel();
        let (settings, ctx) = (settings.clone(), ctx.clone());
        let spawned = std::thread::Builder::new()
            .name("hark-suggestions".to_string())
            .spawn(move || {
                let outcome = unread
                    .recv()
                    .map_err(|_| "Storage is not available.".to_string())
                    .and_then(|unread| look_through(&settings, unread))
                    .unwrap_or_else(|detail| {
                        // Provider errors are safe to log: none quotes a
                        // request, a response or a key.
                        log::warn!("spellbook suggestions: {detail}");
                        Outcome::Failed(detail)
                    });
                let _ = tx.send(outcome);
                crate::app::wake_ui(&ctx);
            });
        match spawned {
            Ok(_) => self.running = Some(rx),
            Err(e) => self.notice = Some(Notice::Failed(e.to_string())),
        }
    }
}

/// Whether an unattended check is worth making now.
fn due(store: &Store, now_ms: i64) -> Result<bool, StoreError> {
    // A check stamped in the future (the clock was set back) does not count.
    let recent = store
        .suggestions_checked_at()?
        .is_some_and(|at| (0..DAY_MS).contains(&now_ms.saturating_sub(at)));
    Ok(!recent && store.unread_dictations()? >= MIN_NEW)
}

/// The check itself, off the UI thread.
fn look_through(settings: &Settings, unread: Unread) -> Result<Outcome, String> {
    let Some(unread) = unread.map_err(|e| e.to_string())? else {
        return Ok(Outcome::NothingNew);
    };
    let provider = hark_pipeline::text_provider(settings)?;
    let client = hark_stt::shared_client().map_err(|e| e.to_string())?;
    let pairs = hark_voice::find_misheard(
        &client,
        &provider,
        &unread.texts,
        &settings.spellbook.terms(),
    )
    .map_err(|e| e.to_string())?;
    let proposed = pairs.len();
    let found = worth_proposing(
        pairs,
        &unread.texts,
        &settings.spellbook.corrector_entries(),
    );
    log::info!(
        "spellbook suggestions: {} dictation(s) checked, {proposed} pair(s) proposed, {} kept",
        unread.texts.len(),
        found.len()
    );
    Ok(Outcome::Checked {
        found,
        through_ms: unread.through_ms,
    })
}

/// Keep the pairs whose `heard` was really dictated and which would change
/// something. The provider's answer is untrusted.
fn worth_proposing(
    pairs: Vec<MisheardPair>,
    texts: &[String],
    entries: &[(String, Vec<String>)],
) -> Vec<NewSuggestion> {
    let mut found: Vec<NewSuggestion> = Vec::new();
    for pair in pairs.into_iter().take(hark_voice::MAX_PAIRS) {
        let (Some(heard), Some(term)) = (tidy(&pair.heard), tidy(&pair.term)) else {
            continue;
        };
        let repeated = found.iter().any(|f| {
            f.heard.to_lowercase() == heard.to_lowercase()
                && f.term.to_lowercase() == term.to_lowercase()
        });
        if repeated || hark_spellbook::route(entries, heard, term) == Route::Corrected {
            continue;
        }
        let seen: usize = texts
            .iter()
            .map(|text| hark_spellbook::occurrences(text, heard))
            .sum();
        if seen > 0 {
            found.push(NewSuggestion {
                heard: heard.to_string(),
                term: term.to_string(),
                seen: u32::try_from(seen).unwrap_or(u32::MAX),
            });
        }
    }
    found
}

fn tidy(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()
        && text.chars().count() <= MAX_TERM_CHARS
        && !text.chars().any(char::is_control)
        && hark_spellbook::phrase_word_count(text) <= MAX_TERM_WORDS)
        .then_some(text)
}

pub(super) fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hark_store::NewDictation;

    fn pair(heard: &str, term: &str) -> MisheardPair {
        MisheardPair {
            heard: heard.into(),
            term: term.into(),
        }
    }

    fn kept(pairs: Vec<MisheardPair>, entries: &[(String, Vec<String>)]) -> Vec<String> {
        let texts = [
            "I cast the Al Drazi commander".to_string(),
            "al drazi again, with madero cloud".to_string(),
        ];
        worth_proposing(pairs, &texts, entries)
            .into_iter()
            .map(|f| format!("{}>{} x{}", f.heard, f.term, f.seen))
            .collect()
    }

    #[test]
    fn only_words_really_dictated_are_proposed_with_how_often_they_were() {
        let pairs = vec![
            pair(" Al Drazi ", "Eldrazi"),
            pair("al drazi", "eldrazi"),
            pair("never said", "Invented"),
            pair("commander", "commander"),
            pair("madero", "Modero"),
        ];
        assert_eq!(
            kept(pairs, &[]),
            ["Al Drazi>Eldrazi x2", "madero>Modero x1"]
        );
    }

    #[test]
    fn what_the_spellbook_already_fixes_is_noise() {
        let entries = [("Modero".to_string(), Vec::new())];
        assert!(kept(vec![pair("madero", "Modero")], &entries).is_empty());
    }

    #[test]
    fn a_rewritten_sentence_or_a_blank_is_not_a_term() {
        let long = "x".repeat(MAX_TERM_CHARS + 1);
        for term in [
            "",
            "  ",
            "two\nlines",
            long.as_str(),
            "six words are too many here",
        ] {
            assert!(
                kept(vec![pair("commander", term)], &[]).is_empty(),
                "{term}"
            );
        }
        let flood = (0..50)
            .map(|n| pair("commander", &format!("T{n}")))
            .collect();
        assert_eq!(kept(flood, &[]).len(), hark_voice::MAX_PAIRS);
    }

    fn dictate(store: &mut Store, ts_ms: i64) {
        store
            .record(
                &NewDictation {
                    ts_ms,
                    raw_text: "words".into(),
                    final_text: "words".into(),
                    voice: "verbatim".into(),
                    stt_provider: "deepgram".into(),
                    stt_model: "nova-3".into(),
                    cleanup_model: None,
                    invocation: None,
                    audio_ms: 1,
                    stt_ms: 1,
                    cleanup_ms: None,
                    total_ms: 1,
                    spellbook_replacements: None,
                    foreground_app: None,
                    delivered: true,
                },
                true,
            )
            .unwrap();
    }

    #[test]
    fn an_unattended_check_waits_for_enough_new_dictations_and_for_a_day() {
        let mut store = Store::open_in_memory().unwrap();
        let now = 10 * DAY_MS;
        for n in 1..MIN_NEW as i64 {
            dictate(&mut store, n);
        }
        assert!(!due(&store, now).unwrap());
        dictate(&mut store, 100);
        assert!(due(&store, now).unwrap());

        store.save_suggestions(&[], 100, now).unwrap();
        for n in 0..MIN_NEW as i64 {
            dictate(&mut store, 200 + n);
        }
        assert!(!due(&store, now + DAY_MS - 1).unwrap());
        assert!(due(&store, now + DAY_MS).unwrap());
        assert!(due(&store, now - 1).unwrap(), "the clock was set back");
    }

    #[test]
    fn turning_suggestions_off_forgets_a_check_in_flight() {
        let (_tx, rx) = mpsc::channel();
        let mut check = Check {
            running: Some(rx),
            notice: Some(Notice::NothingNew),
            ..Check::default()
        };
        check.tick(&egui::Context::default(), &Settings::default(), None, true);
        assert!(!check.is_running() && check.notice().is_none());
    }
}
