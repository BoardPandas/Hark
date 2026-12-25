//! Meeting mode, worker side (plan §4): record a call's two channels, show a
//! live Me/Them transcript, then refine, summarize and archive it once the call
//! ends. Everything here runs on worker threads; the app sees only
//! [`MeetingEvent`]s and sends [`MeetingHandle`] commands.
//!
//! Threads, and why each exists:
//! - the **coordinator** (`coordinator.rs`) owns the detector and the active
//!   recording, and drains capture every 100 ms. Nothing on it blocks on the
//!   network.
//! - one **live transcriber** per meeting (`live.rs`) runs the chunks through
//!   the dictation provider, FIFO across both channels (so each channel stays
//!   sequential), and never blocks capture.
//! - one **finisher** per meeting (`finish.rs`) does the slow after-call work:
//!   the MP3 archive, the Deepgram final pass, the summary. A new meeting can
//!   start while an older one is still finishing.
//! - one **retry scheduler** per coordinator (`pending.rs`) sleeps until a
//!   final pass that could not reach Deepgram is due to be tried again.
//!
//! Meeting mode never touches the push-to-talk pipeline: its own capture
//! streams, its own state machine, its own threads. Dictation keeps working
//! during a meeting and never counts as one.
//!
//! Content hygiene as everywhere else: segments, notes and titles travel in
//! events to the UI and the database only. None of these types derive
//! `Debug`, and no log line carries text or audio.

mod coordinator;
mod echo;
mod finish;
mod gemini_final;
mod live;
mod notes_refresh;
mod pending;
mod protection;
mod recorder;
mod rerun;
mod silence;
mod speakers;
mod status;
mod watchdog;

pub use coordinator::{run, MeetingHandle};
pub use finish::DEEPGRAM_ACCOUNT;
pub use gemini_final::covers_saved_lines;
pub use hark_meeting::Answer;
pub use hark_stt::meeting::FailureKind;
pub use notes_refresh::NotesRequest;
pub use protection::{try_claim_audio_eviction, AudioEviction};
pub use speakers::NamedSpeaker;
pub use status::{Failure, TranscriptStatus};

/// How a meeting started. Stored with the meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Manual,
    /// Detected, and the user accepted the prompt.
    Ask,
    /// Detected and started without asking (auto mode).
    Auto,
}

impl Trigger {
    pub fn label(self) -> &'static str {
        match self {
            Trigger::Manual => "manual",
            Trigger::Ask => "ask",
            Trigger::Auto => "auto",
        }
    }
}

/// One transcript line. `channel` 0 = Me, 1 = Them; `speaker` is the
/// diarized speaker within Them after the final pass (0-based).
pub struct LiveSegment {
    pub channel: u8,
    pub speaker: Option<u32>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Everything the app needs to create the meeting's row and show it live.
pub struct StartedMeeting {
    pub id: String,
    /// Unix ms.
    pub started_ms: i64,
    pub trigger: Trigger,
    /// The detected app's id, when detection started it.
    pub app: Option<String>,
    /// The live provider's label, stored with the meeting.
    pub stt_provider: String,
    /// `false` when only the microphone could be captured.
    pub system_audio: bool,
}

/// Worker -> UI. Also the app's cue for database writes (it owns the store).
pub enum MeetingEvent {
    /// Ask mode: "<name> is using your mic. Take meeting notes?"
    Prompt {
        app: String,
        name: String,
    },
    /// The prompted app let go of the mic, or a manual start made it moot.
    PromptRetracted,
    Started(StartedMeeting),
    Segment {
        id: String,
        segment: LiveSegment,
    },
    /// The detected meeting's app released the mic: notes stop at `at_ms`
    /// (unix ms) unless it takes the mic back. `app` is the display name.
    AutoStopPending {
        id: String,
        at_ms: i64,
        app: String,
    },
    /// The app took the mic back before the stop: recording goes on.
    AutoStopCancelled {
        id: String,
    },
    /// Capture stopped; the meeting is finishing (final pass, notes, archive).
    Stopped {
        id: String,
        ended_ms: i64,
    },
    /// The final pass replaced the live transcript.
    Refined {
        id: String,
        segments: Vec<LiveSegment>,
        /// Check Gemini output against persisted lines, including on restart.
        check_coverage: bool,
        /// Acknowledge only after the storage transaction commits.
        saved: std::sync::mpsc::Sender<Result<SaveOutcome, String>>,
    },
    /// The manual pass returned a transcript. Only replace existing text with consent.
    Reprocessed {
        id: String,
        segments: Vec<LiveSegment>,
        allow_replace: bool,
        saved: std::sync::mpsc::Sender<Result<SaveOutcome, String>>,
    },
    ReprocessFinished {
        id: String,
        error: Option<String>,
    },
    /// The final pass's persisted status changed; `None` clears it.
    TranscriptStatus {
        id: String,
        status: Option<TranscriptStatus>,
    },
    /// Speaker names after a final pass: guesses, and the "Your name" row.
    /// The storage worker never lets a guess overwrite a user's name.
    SpeakerNames {
        id: String,
        names: Vec<NamedSpeaker>,
    },
    /// Notes JSON (`hark_voice::MeetingNotes`) and the suggested title.
    Notes {
        id: String,
        notes_json: String,
        title: String,
    },
    /// A notes rewrite after moved lines (or a re-run) began.
    NotesRefreshStarted {
        id: String,
    },
    /// Rewritten notes JSON. Clears the stale stamp only if it is not newer
    /// than `requested_ms`; never changes the title.
    NotesRefreshed {
        id: String,
        notes_json: String,
        requested_ms: i64,
    },
    /// The rewrite failed; the old notes stay. `reason` is a slug
    /// (`no-provider`, `notes-off`, `timeout`, ...), never content.
    NotesRefreshFailed {
        id: String,
        reason: &'static str,
    },
    /// Finishing is complete; `audio_bytes` is what the meeting's audio takes on disk.
    Finished {
        id: String,
        audio_bytes: u64,
    },
    /// Something the user should know that did not stop the meeting (no
    /// system audio, final pass failed, no summary). Labels only, no content.
    Notice {
        id: Option<String>,
        text: String,
    },
    /// The meeting could not be kept (nothing was recorded).
    Failed {
        id: Option<String>,
        detail: String,
    },
    /// Re-check the storage cap now; never evict these ids.
    EnforceAudioCap {
        protected: Vec<String>,
    },
}

/// Storage can deliberately retain an existing transcript when a Gemini
/// result is incomplete. This finishes the job without scheduling a retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveOutcome {
    Replaced,
    Kept,
}

/// Only a processing worker waits. The reply follows the write through
/// the queue. Dropping it signals failure, but a timeout could abandon a
/// write that still commits and leave the recording scheduled for upload.
fn save_transcript(
    events: &std::sync::mpsc::Sender<MeetingEvent>,
    event: impl FnOnce(std::sync::mpsc::Sender<Result<SaveOutcome, String>>) -> MeetingEvent,
) -> Result<SaveOutcome, String> {
    let (saved, done) = std::sync::mpsc::channel();
    events
        .send(event(saved))
        .map_err(|_| "The storage worker is unavailable.")?;
    done.recv()
        .map_err(|_| "Hark could not confirm that the transcript was saved.")?
}

/// A friendly name for a detected app id, for the prompt.
pub fn app_display_name(app: &str) -> String {
    let name = match app {
        "msteams_8wekyb3d8bbwe"
        | "teams.exe"
        | "ms-teams.exe"
        | "com.microsoft.teams"
        | "com.microsoft.teams2" => "Teams",
        "zoom.exe" | "us.zoom.xos" => "Zoom",
        "webex.exe" | "ciscocollabhost.exe" | "com.cisco.webexmeetingsapp" | "com.cisco.webex" => {
            "Webex"
        }
        "slack.exe" | "com.tinyspeck.slackmacgap" => "Slack",
        "discord.exe" | "com.hnc.discord" => "Discord",
        "goto.exe" | "com.logmein.goto" => "GoTo",
        "ringcentral.exe" | "com.ringcentral.glip" => "RingCentral",
        "elevate uc.exe" => "Elevate",
        "chrome.exe" | "com.google.chrome" | "chrome" | "google-chrome" => "Chrome",
        "msedge.exe" | "com.microsoft.edgemac" | "msedge" | "microsoft-edge" => "Edge",
        "firefox.exe" | "org.mozilla.firefox" | "firefox" => "Firefox",
        "brave.exe" | "com.brave.browser" | "brave" | "brave-browser" => "Brave",
        "com.apple.safari" => "Safari",
        // Linux binaries, including distro wrapper spellings.
        "zoom" => "Zoom",
        "teams" | "teams-for-linux" => "Teams",
        "webex" => "Webex",
        "slack" => "Slack",
        "discord" => "Discord",
        "chromium" | "chromium-browser" => "Chromium",
        other => return other.trim_end_matches(".exe").to_string(),
    };
    name.to_string()
}

/// Whether this OS supports native meeting audio capture: true on Windows
/// and Linux always, and on macOS 14.2+ (the loopback module owns the check).
/// The UI hides Meetings where this is false.
pub fn meetings_supported() -> bool {
    hark_audio::loopback::supported()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_apps_get_friendly_names_and_unknown_ones_lose_exe() {
        for id in hark_meeting::detect::DEFAULT_APPS {
            let id = id.to_lowercase();
            assert_ne!(app_display_name(&id), id.trim_end_matches(".exe"), "{id}");
        }
        for (id, name) in [
            ("msteams_8wekyb3d8bbwe", "Teams"),
            ("zoom.exe", "Zoom"),
            ("elevate uc.exe", "Elevate"),
            ("firefox", "Firefox"),
            ("google-chrome", "Chrome"),
            ("chromium-browser", "Chromium"),
            ("teams-for-linux", "Teams"),
            ("microsoft-edge", "Edge"),
        ] {
            assert_eq!(app_display_name(id), name, "{id}");
        }
        assert_eq!(app_display_name("whereby.exe"), "whereby");
        assert_eq!(app_display_name("flatpak-unknown"), "flatpak-unknown");
    }

    #[test]
    fn trigger_labels_match_the_store_contract() {
        assert_eq!(
            [Trigger::Manual, Trigger::Ask, Trigger::Auto].map(Trigger::label),
            ["manual", "ask", "auto"]
        );
    }
}
