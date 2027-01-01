//! Tray icon visuals (spec §3.8): the tray-level state, its tooltip line,
//! and simple programmatically drawn RGBA icons. Polished icon assets are
//! Phase 5; these stay legible at taskbar size by using one bold shape per
//! state, and the tooltip always carries the words (guardrails §3: color
//! never conveys a state alone).

use crate::pipeline::PipelineStatus;
use crate::theme;

/// Icon bitmap edge in pixels; the OS scales down as needed.
pub const SIZE: u32 = 32;

/// Windows caps tray tooltips at 127 characters and cuts longer strings
/// mid-word, so we truncate ourselves with an ellipsis.
const TOOLTIP_MAX: usize = 127;

/// What the icon can express: `PipelineStatus` with the failure causes
/// collapsed into needs-key / failed / stopped groups. The tooltip carries
/// the detail text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrayState {
    /// Accent ring: listening for the chord.
    Idle,
    /// Red disc: capturing audio.
    Recording,
    /// Accent disc: request in flight.
    Processing,
    /// Amber disc + "!": key missing, unreadable, or rejected.
    NeedsKey,
    /// Red disc + "!": the last dictation failed (network, provider,
    /// injection); the pipeline is still listening.
    Error,
    /// Gray disc + "!": pipeline not running for a non-key reason.
    Stopped,
}

pub fn state(status: &PipelineStatus) -> TrayState {
    match status {
        PipelineStatus::Idle => TrayState::Idle,
        PipelineStatus::Recording | PipelineStatus::HandsFree => TrayState::Recording,
        // Loading the model is work in flight, same as a request: the tray
        // shows the processing state rather than inventing a fourth icon.
        PipelineStatus::Processing | PipelineStatus::LoadingModel => TrayState::Processing,
        PipelineStatus::Errored {
            key_related: true, ..
        }
        | PipelineStatus::Stopped {
            key_issue: Some(_), ..
        } => TrayState::NeedsKey,
        PipelineStatus::Errored { .. } => TrayState::Error,
        PipelineStatus::Stopped { .. } => TrayState::Stopped,
        // Nothing is broken: the tray must not go red for "we heard nothing".
        PipelineStatus::Hint { .. } => TrayState::Idle,
    }
}

/// One honest line per state. `chord` is the configured PTT chord.
pub fn tooltip(status: &PipelineStatus, chord: &str) -> String {
    let line = match status {
        PipelineStatus::Idle => format!("Hark: listening for {}", hark_hotkey::pretty_chord(chord)),
        PipelineStatus::Recording => "Hark: recording".to_string(),
        PipelineStatus::HandsFree => format!(
            "Hark: recording hands-free. Tap {} to stop",
            hark_hotkey::pretty_chord(chord)
        ),
        PipelineStatus::Processing => "Hark: processing".to_string(),
        PipelineStatus::LoadingModel => "Hark: loading the on-device model".to_string(),
        PipelineStatus::Errored { detail, .. } => {
            format!("Hark: last dictation failed. {detail}")
        }
        PipelineStatus::Hint { detail, .. } => format!("Hark: {detail}"),
        PipelineStatus::Stopped {
            key_issue: Some(issue),
            ..
        } => format!("Hark: {} Open Settings from the tray menu.", issue.label()),
        PipelineStatus::Stopped { detail, .. } => format!("Hark: stopped. {detail}"),
    };
    truncate(line)
}

fn truncate(line: String) -> String {
    if line.chars().count() <= TOOLTIP_MAX {
        return line;
    }
    let mut cut: String = line.chars().take(TOOLTIP_MAX - 1).collect();
    cut.push('\u{2026}');
    cut
}

/// Disc radius and the hole radius of the idle ring, in pixels.
const OUTER: f32 = 13.0;
const INNER: f32 = 8.0;

/// Draw the icon for a state as straight (non-premultiplied) RGBA,
/// `SIZE * SIZE * 4` bytes.
/// The tray icon for `state`, ready to hand to the OS. Both surfaces build
/// icons, so this lives next to the pixels rather than in either of them.
pub fn build(state: TrayState) -> tray_icon::Icon {
    tray_icon::Icon::from_rgba(rgba(state), SIZE, SIZE)
        .expect("the RGBA buffer is SIZE*SIZE*4 by construction")
}

pub fn rgba(state: TrayState) -> Vec<u8> {
    let (color, hollow, bang) = match state {
        TrayState::Idle => (theme::TRAY_ACCENT, true, false),
        TrayState::Recording => (theme::DANGER, false, false),
        TrayState::Processing => (theme::TRAY_ACCENT, false, false),
        TrayState::NeedsKey => (theme::WARNING, false, true),
        TrayState::Error => (theme::DANGER, false, true),
        TrayState::Stopped => (theme::TRAY_STOPPED, false, true),
    };
    let size = SIZE as usize;
    let mut buf = vec![0u8; size * size * 4];
    let center = SIZE as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - center;
            let dy = y as f32 + 0.5 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            // 1.0 deep inside the disc, 0.0 outside, a ~1 px soft edge.
            let mut alpha = (OUTER - dist + 0.5).clamp(0.0, 1.0);
            if hollow {
                alpha = alpha.min((dist - INNER + 0.5).clamp(0.0, 1.0));
            }
            if alpha <= 0.0 {
                continue;
            }
            let px = if bang && in_bang(x, y) {
                theme::TRAY_MARK
            } else {
                color
            };
            let i = (y * size + x) * 4;
            buf[i] = px.r();
            buf[i + 1] = px.g();
            buf[i + 2] = px.b();
            buf[i + 3] = (alpha * 255.0) as u8;
        }
    }
    buf
}

/// The exclamation mark: a 4 px wide bar and a square dot, centered.
fn in_bang(x: usize, y: usize) -> bool {
    (14..=17).contains(&x) && ((9..=16).contains(&y) || (19..=22).contains(&y))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [TrayState; 6] = [
        TrayState::Idle,
        TrayState::Recording,
        TrayState::Processing,
        TrayState::NeedsKey,
        TrayState::Error,
        TrayState::Stopped,
    ];

    fn pixel(buf: &[u8], x: usize, y: usize) -> [u8; 4] {
        let i = (y * SIZE as usize + x) * 4;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    #[test]
    fn every_state_draws_a_distinct_correctly_sized_icon() {
        let icons: Vec<_> = ALL.iter().map(|s| rgba(*s)).collect();
        for (i, icon) in icons.iter().enumerate() {
            assert_eq!(icon.len(), (SIZE * SIZE * 4) as usize, "{:?}", ALL[i]);
            for (j, other) in icons.iter().enumerate().skip(i + 1) {
                assert_ne!(icon, other, "{:?} vs {:?}", ALL[i], ALL[j]);
            }
        }
    }

    #[test]
    fn idle_is_a_ring_and_processing_a_disc() {
        // Same accent color; the hole is what tells them apart.
        let center = (SIZE / 2) as usize;
        assert_eq!(pixel(&rgba(TrayState::Idle), center, center)[3], 0);
        assert_eq!(pixel(&rgba(TrayState::Processing), center, center)[3], 255);
    }

    #[test]
    fn failure_states_carry_a_contrasting_exclamation_mark() {
        for state in [TrayState::NeedsKey, TrayState::Error, TrayState::Stopped] {
            assert_eq!(
                pixel(&rgba(state), 16, 12),
                theme::TRAY_MARK.to_array(),
                "{state:?}"
            );
        }
        // Recording is a plain disc: same spot stays the fill color.
        assert_eq!(
            pixel(&rgba(TrayState::Recording), 16, 12),
            theme::DANGER.to_array()
        );
    }

    #[test]
    fn every_pipeline_status_maps_to_the_expected_tray_state() {
        let detail = "boom".to_string();
        let cases = [
            (PipelineStatus::Idle, TrayState::Idle),
            (PipelineStatus::Recording, TrayState::Recording),
            (PipelineStatus::HandsFree, TrayState::Recording),
            (PipelineStatus::Processing, TrayState::Processing),
            (
                PipelineStatus::Errored {
                    detail: detail.clone(),
                    key_related: true,
                },
                TrayState::NeedsKey,
            ),
            (
                PipelineStatus::Errored {
                    detail: detail.clone(),
                    key_related: false,
                },
                TrayState::Error,
            ),
            (
                PipelineStatus::Stopped {
                    detail: detail.clone(),
                    key_issue: Some(crate::pipeline::KeyIssue::Missing),
                },
                TrayState::NeedsKey,
            ),
            (
                PipelineStatus::Stopped {
                    detail,
                    key_issue: None,
                },
                TrayState::Stopped,
            ),
        ];
        for (status, expected) in cases {
            assert_eq!(state(&status), expected);
        }
    }

    #[test]
    fn tooltips_name_the_state_and_the_chord() {
        let idle = tooltip(&PipelineStatus::Idle, "LCtrl+LWin");
        let expected = if cfg!(target_os = "macos") {
            "Left Ctrl + Left Command"
        } else {
            "Left Ctrl + Left Win"
        };
        assert!(idle.contains(expected), "{idle}");
        let errored = tooltip(
            &PipelineStatus::Errored {
                detail: "request to deepgram timed out".to_string(),
                key_related: false,
            },
            "F13",
        );
        assert!(errored.contains("deepgram timed out"), "{errored}");
    }

    #[test]
    fn a_locked_keychain_is_not_a_missing_key() {
        use hark_keychain::KeyError;
        let missing = PipelineStatus::key_failure(&KeyError::Missing {
            account: "deepgram".into(),
            env_var: "HARK_STT_KEY".into(),
        });
        let locked = PipelineStatus::key_failure(&KeyError::Backend {
            account: "deepgram".into(),
            detail: "locked".into(),
        });
        assert!(tooltip(&missing, "F9").contains("No STT key yet"));
        assert!(tooltip(&locked, "F9").contains("Can't read the STT key"));
        assert_eq!(state(&locked), TrayState::NeedsKey);
        assert!(matches!(locked, PipelineStatus::Stopped {
            key_issue: Some(crate::pipeline::KeyIssue::Unreadable), detail
        } if detail.contains("locked")));
    }

    #[test]
    fn long_details_truncate_to_the_windows_tooltip_cap() {
        let long = tooltip(
            &PipelineStatus::Stopped {
                detail: "x".repeat(300),
                key_issue: None,
            },
            "F13",
        );
        assert_eq!(long.chars().count(), TOOLTIP_MAX);
        assert!(long.ends_with('\u{2026}'));
    }
}
