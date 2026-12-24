//! The bundled test clip for the settings "Test connection" flow.
//!
//! The desktop app transcribes this clip through the user's configured
//! provider to validate auth, model name, and the full request path without
//! recording live audio. Embedded (not read from disk) because the release
//! binary must carry it; the spike example keeps reading the same file from
//! `fixtures/` so the two can never drift.
//!
//! The clip is ~10 s of 16 kHz mono speech (`fixtures/expected.txt` holds the
//! reference transcript used by the spike's Levenshtein check).

/// Complete WAV bytes, ready for [`crate::SttProvider::transcribe`].
pub const SPIKE_WAV: &[u8] = include_bytes!("../fixtures/spike_clip.wav");
