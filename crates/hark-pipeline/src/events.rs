//! Advisory events the pipeline emits toward the UI over the channel passed
//! to [`run`](crate::run). Sends are non-blocking and best-effort: a
//! disconnected receiver is ignored, so dictation never waits on (or fails
//! because of) the UI.

/// One completed dictation. This is the sanctioned in-process carrier of
/// transcript content: its only destinations are the local history database
/// and the history panel. Deliberately no `Debug` impl, so the content
/// cannot drift into a log line via `{:?}` (logging discipline stays
/// counts, millis, and labels).
#[derive(Clone)]
pub struct DictationRecord {
    /// The raw STT transcript, exactly as the provider returned it.
    pub raw_text: String,
    /// The injected text (after spellbook passes and optional cleanup).
    pub final_text: String,
    /// Voice label that actually ran ("verbatim" when cleanup was off or
    /// degraded), for display next to the entry.
    pub voice: String,
    /// STT provider label (config taxonomy, e.g. "deepgram").
    pub stt_provider: String,
    /// STT model label (e.g. "nova-3").
    pub stt_model: String,
    /// Cleanup model label, present only when a cleanup response actually
    /// shaped the final text.
    pub cleanup_model: Option<String>,
    /// The invocation trigger phrase that fired, when the final text is
    /// canned text rather than something the user actually said. Drives the
    /// history badge, and tells the stats counter to value the words the
    /// user *spoke* rather than the ones Hark pasted.
    pub invocation: Option<String>,
    /// Duration of the assembled clip sent to the provider.
    pub audio_ms: u64,
    /// STT request wall time.
    pub stt_ms: u64,
    /// Cleanup request wall time, present only when cleanup shaped the text.
    pub cleanup_ms: Option<u64>,
    /// Release-to-inject wall time (the product metric).
    pub total_ms: u64,
    /// Actual spellbook replacements across both passes. Unknown for imported
    /// historical records; zero is a measured absence of replacements.
    pub spellbook_replacements: Option<u64>,
    /// App name observed at dictation start when explicitly enabled. Never a
    /// window title, document title, executable path, or continuously sampled
    /// activity. None also covers unavailable platform metadata.
    pub foreground_app: Option<String>,
}

/// Where a dictation ended when it did not inject. Labels only; the
/// accompanying detail string carries error summaries, never key material
/// and never transcript content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailStage {
    /// The hold was too short to be speech (a tap, a misfire). Stopped before
    /// any request was sent. Informational, not an error.
    GatedTooShort,
    /// Nothing loud enough to be speech was captured. Stopped before any
    /// request was sent. Informational, but unlike a misfire this one may mean
    /// the user's microphone is misconfigured, so the UI can offer help.
    GatedTooQuiet,
    /// Window assembly failed (ring buffer / resample error).
    Audio,
    /// The STT request failed (after the single eligible retry).
    Transcribe,
    /// The provider rejected the credential. Only this failure links to key settings.
    TranscribeKey,
    /// The provider returned an empty transcript; nothing to inject.
    /// Informational, not an error.
    EmptyTranscript,
    /// Injection into the focused app failed.
    Inject,
    /// An edit was asked for with no text selected. Informational, not an
    /// error: no text was sent and nothing changed.
    NothingSelected,
    /// The selected text was not edited: no text provider, a selection that
    /// could not be read or is too long, a failed transcription, or no usable
    /// answer. The selection is as it was, and nothing is held for a retry.
    Edit,
    /// The chord's release was never delivered and the hold had already run
    /// past the maximum, so the recording was thrown away instead of
    /// transcribed. Informational: nothing is broken, and the audio after the
    /// user actually let go is whatever the room was doing.
    Abandoned,
    /// The dictation panicked due to a bug in Hark. Reporting it keeps the
    /// UI from staying on "Processing…" until the user force-quits.
    Internal,
}

impl FailStage {
    pub(crate) fn transcription(error: &hark_stt::SttError) -> Self {
        match error {
            hark_stt::SttError::Auth { status: 401, .. } => Self::TranscribeKey,
            _ => Self::Transcribe,
        }
    }
}

/// What the pipeline tells the UI.
#[derive(Clone)]
pub enum PipelineEvent {
    /// The chord went down; audio is being captured.
    Recording,
    /// The recording in progress is hands-free: it goes on with the keys up
    /// until the chord is tapped, Esc is pressed, or `max_hold_s` runs out.
    HandsFree,
    /// The chord released; encode + STT request are in flight.
    Processing,
    /// The on-device model is being read into RAM. Emitted only when a
    /// dictation has to wait for it (mid-preload, or after a failed preload;
    /// the engine then stays resident), because that wait is a multi-second
    /// pause and the UI must be able to say why rather than looking hung.
    LoadingLocalModel,
    /// The dictation injected successfully; the record goes to history.
    Injected(Box<DictationRecord>),
    /// The last dictated transcript was re-injected via the paste-last
    /// shortcut. Shows brief insertion feedback without recording a duplicate
    /// history row or inflating stats.
    PastedLast,
    /// The selected text was replaced by the user's spoken edit of it. Not a
    /// dictation: it is kept out of history and stats. Carries the new text so
    /// the paste-last shortcut can insert it again.
    Edited { text: String },
    /// An in-progress hold was cancelled because a longer shortcut sharing
    /// push-to-talk's keys took over (e.g. `LCtrl+LWin+V`), or a hands-free
    /// recording was discarded with Esc. Returns status and overlay to idle
    /// silently.
    Cancelled,
    /// The dictation ended without injecting.
    Failed { stage: FailStage, detail: String },
    /// The words were transcribed, spellbook-corrected and cleaned, but the
    /// paste into the focused app failed. Replaces `Failed { Inject }` for this
    /// case: the record is the user's text, delivered so it is not thrown away.
    /// `detail` is an error summary, never transcript content.
    NotPasted {
        record: Box<DictationRecord>,
        detail: String,
    },
    /// Whether the worker is holding the audio of a dictation whose
    /// transcription failed, in memory only, so the user can ask for a retry.
    /// Sent after the matching `Failed { Transcribe }` (`held: true`), when a
    /// retry fails or is refused while the clip is still held, when the clip is
    /// dropped because a later dictation succeeded, and when a retry request
    /// finds nothing held (`held: false`). The UI keeps its banner in step with
    /// this rather than guessing from other events.
    ClipHeld { held: bool },
    /// A retry of the held clip produced text. It was **not** pasted: the user
    /// asked from Hark's own window, so the cursor is no longer where the
    /// dictation was aimed. The clip is gone; the text is the UI's to keep.
    Recovered(Box<DictationRecord>),
    /// Not about any one dictation: a push-to-talk key (its config name, e.g.
    /// "F12") is being intercepted by another program, typically a key
    /// remapper. Arrives mid-hold, at most once per key per pipeline run. The
    /// chord keeps working, but the other program acts on every press too.
    ShortcutIntercepted { key: String },
}
