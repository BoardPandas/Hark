//! Metric cards and contextual panels. Missing historical inputs stay unknown.
use crate::theme;
use crate::ui::{format, widgets};
use egui::{RichText, Ui};
use hark_config::Settings;
use hark_store::{InsightSummary, Insights, Stats};

struct Metric {
    label: &'static str,
    /// Drawn in `hue` before the label; the label names the metric.
    icon: &'static str,
    hue: theme::Hue,
    value: String,
    note: String,
}

fn metric_label(ui: &Ui, metric: &Metric) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let small = egui::TextStyle::Small.resolve(ui.style());
    let mut job = LayoutJob::default();
    job.append(
        metric.icon,
        0.0,
        TextFormat::simple(
            egui::FontId::new(small.size, theme::icon()),
            theme::hue(ui.visuals(), metric.hue),
        ),
    );
    job.append(
        metric.label,
        6.0,
        TextFormat::simple(small, ui.visuals().weak_text_color()),
    );
    job
}

fn metrics(ui: &mut Ui, values: &[Metric]) {
    let columns = if ui.available_width() >= theme::METRIC_MIN_WIDTH * 4.0 + theme::GAP * 3.0 {
        4
    } else if ui.available_width() >= theme::METRIC_MIN_WIDTH * 2.0 + theme::GAP {
        2
    } else {
        1
    };
    for row in values.chunks(columns) {
        ui.columns(row.len(), |columns| {
            for (ui, metric) in columns.iter_mut().zip(row) {
                theme::card(ui, |ui| {
                    ui.label(metric_label(ui, metric));
                    ui.add_space(theme::ROW_GAP);
                    ui.label(RichText::new(&metric.value).size(theme::STAT_SIZE));
                    ui.add_space(theme::GAP);
                    widgets::caption(ui, &metric.note);
                });
            }
        });
        ui.add_space(theme::GAP);
    }
}

fn ms(value: Option<i64>) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{:.2} s", v as f64 / 1000.0))
}

pub fn overview_metrics(ui: &mut Ui, s: &InsightSummary) {
    let coverage = if s.timed_dictations == s.dictations && s.dictations > 0 {
        "Estimated from clip duration".into()
    } else {
        format!("{} of {} clips measured", s.timed_dictations, s.dictations)
    };
    metrics(
        ui,
        &[
            Metric {
                label: "Words dictated",
                icon: theme::icons::WAVEFORM,
                hue: theme::Hue::Blue,
                value: format::count(s.words),
                note: format!("{} dictations", format::count(s.dictations)),
            },
            Metric {
                label: "Time saved",
                icon: theme::icons::CLOCK,
                hue: theme::Hue::Green,
                value: s
                    .estimated_saved_ms()
                    .map(format::duration)
                    .unwrap_or_else(|| "—".into()),
                note: format!(
                    "Estimate vs. 40 WPM · {} measured clips",
                    s.timed_dictations
                ),
            },
            Metric {
                label: "Dictation pace",
                icon: theme::icons::CHART_BAR,
                hue: theme::Hue::Teal,
                value: s
                    .estimated_wpm()
                    .map_or_else(|| "—".into(), |v| format!("{v:.0} wpm")),
                note: coverage,
            },
            Metric {
                label: "Median latency",
                icon: theme::icons::CLOCK_COUNTER_CLOCKWISE,
                hue: theme::Hue::Gold,
                value: ms(s.median_ms),
                note: "Release → text at cursor".into(),
            },
        ],
    );
}

pub fn apps(ui: &mut Ui, data: &Insights, settings: &Settings) -> bool {
    ui.label(RichText::new("Where you find your words").text_style(theme::subheading()));
    widgets::caption(ui, "Dictations by app · selected period");
    ui.add_space(theme::ROW_GAP);
    if data.apps.is_empty() {
        ui.label(if settings.insights.track_apps { "No app labels have been recorded yet. Detection may be unavailable on your desktop." }
            else { "App statistics are off. Enable optional local app tracking in Privacy to see them here." });
    } else {
        // One hue per series; the label above each bar names it.
        for (app, hue) in data.apps.iter().take(5).zip(theme::Hue::ALL) {
            let share = app.dictations as f32 / data.period.dictations.max(1) as f32;
            ui.label(format!(
                "{} · {} dictations ({:.0}%)",
                app.label,
                app.dictations,
                share * 100.0
            ));
            ui.add(
                egui::ProgressBar::new(share)
                    .fill(theme::hue(ui.visuals(), hue))
                    .desired_height(theme::GAP),
            );
            ui.add_space(theme::GAP);
        }
        if data.apps.len() > 5 {
            widgets::caption(ui, format!("{} other recorded apps", data.apps.len() - 5));
        }
    }
    if data.unknown_app_dictations > 0 {
        widgets::caption(
            ui,
            format!(
                "{} dictations have no app label.",
                data.unknown_app_dictations
            ),
        );
    }
    if !settings.insights.track_apps && !data.apps.is_empty() {
        widgets::caption(
            ui,
            "Collection is off. Previously recorded labels remain until stats are reset or expire.",
        );
    }
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        widgets::caption(ui, "App detection is unavailable on Wayland.");
    }
    ui.add_space(theme::GAP);
    ui.button("Privacy settings").clicked()
}

pub fn voice(ui: &mut Ui, data: &Insights, settings: &Settings) -> bool {
    let s = &data.period;
    theme::card(ui, |ui| {
        widgets::caption(ui, "YOUR RHYTHM");
        ui.label(
            RichText::new(data.peak_hour.map_or_else(
                || "Your next idea starts here.".into(),
                |hour| format!("Your busiest hour: {hour:02}:00–{hour:02}:59"),
            ))
            .font(theme::hero_font()),
        );
        widgets::caption(
            ui,
            "Based on recorded dictation times in the selected period, in your local timezone.",
        );
    });
    ui.add_space(theme::ROW_GAP);
    metrics(
        ui,
        &[
            Metric {
                label: "Spellbook terms",
                icon: theme::icons::BOOK_OPEN,
                hue: theme::Hue::Violet,
                value: format::count(settings.spellbook.entries.len() as i64),
                note: "Your current vocabulary".into(),
            },
            Metric {
                label: "Dictionary corrections",
                icon: theme::icons::PENCIL_SIMPLE,
                hue: theme::Hue::Teal,
                value: if s.measured_corrections > 0 {
                    format::count(s.corrections)
                } else {
                    "—".into()
                },
                note: format!(
                    "{} of {} dictations measured",
                    s.measured_corrections, s.dictations
                ),
            },
            Metric {
                label: "Invocations used",
                icon: theme::icons::LIGHTNING,
                hue: theme::Hue::Rose,
                value: format::count(s.invocations),
                note: "Selected period".into(),
            },
            Metric {
                label: "Invocation output",
                icon: theme::icons::COPY,
                hue: theme::Hue::Gold,
                value: format::count(s.expanded_words),
                note: "Output words, including surrounding speech".into(),
            },
        ],
    );
    ui.add_space(theme::ROW_GAP);
    let mut privacy = false;
    theme::card(ui, |ui| {
        ui.label(RichText::new("Words and phrases you return to").text_style(theme::subheading()));
        ui.add_space(theme::ROW_GAP);
        if let Some(patterns) = &data.patterns {
            if patterns.words.is_empty() {
                ui.label("There isn’t enough retained text in this period yet.");
            } else {
                for word in patterns.words.iter().take(5) {
                    ui.label(format!("{} · {} uses", word.text, word.count));
                }
                ui.add_space(theme::ROW_GAP);
                if let Some(phrase) = patterns.phrases.first() {
                    ui.label(RichText::new(format!("“{}”", phrase.text)).font(theme::hero_font()));
                    widgets::caption(ui, format!("{} uses in analyzed history", phrase.count));
                } else {
                    ui.label("No repeated phrase in the analyzed history yet.");
                }
            }
            ui.add_space(theme::ROW_GAP);
            widgets::caption(ui, format!("{} of {} retained dictations analyzed locally. Common words and invocation expansions are excluded.", patterns.sampled_dictations, patterns.matching_dictations));
            if patterns.truncated {
                widgets::caption(
                    ui,
                    "Analysis is limited to recent history to keep Hark responsive.",
                );
            }
        } else {
            ui.label("Word and phrase insights are off. Optional analysis runs on this device using retained history; it does not upload transcripts.");
        }
        ui.add_space(theme::GAP);
        privacy = ui.button("Privacy settings").clicked();
    });
    privacy
}

pub fn performance(ui: &mut Ui, data: &Insights) {
    let s = &data.period;
    metrics(
        ui,
        &[
            Metric {
                label: "Median latency",
                icon: theme::icons::CLOCK_COUNTER_CLOCKWISE,
                hue: theme::Hue::Gold,
                value: ms(s.median_ms),
                note: "Half of recorded completions".into(),
            },
            Metric {
                label: "95th percentile",
                icon: theme::icons::CHART_BAR,
                hue: theme::Hue::Rose,
                value: ms(s.p95_ms),
                note: "95% of recorded completions".into(),
            },
            Metric {
                label: "Completed dictations",
                icon: theme::icons::MICROPHONE,
                hue: theme::Hue::Blue,
                value: format::count(s.dictations),
                note: "Selected period".into(),
            },
            Metric {
                label: "Average clip",
                icon: theme::icons::WAVEFORM,
                hue: theme::Hue::Violet,
                value: s
                    .mean_clip_ms()
                    .map(format::duration)
                    .unwrap_or_else(|| "—".into()),
                note: format!("{} measured clips", s.timed_dictations),
            },
        ],
    );
    ui.add_space(theme::ROW_GAP);
    theme::card(ui, |ui| {
        ui.label(
            RichText::new("From key release to your next sentence").text_style(theme::subheading()),
        );
        widgets::caption(ui, "Latency is the wait after you release the shortcut until text is delivered. These are completed dictations, not a success-rate measure.");
        ui.add_space(theme::ROW_GAP);
        if data.providers.is_empty() {
            ui.label("No recorded completions in this period.");
        }
        for provider in &data.providers {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                match theme::provider_chip(&provider.label) {
                    Some((hue, name)) => {
                        theme::chip(ui, hue, None, name);
                    }
                    None => {
                        ui.label(RichText::new(&provider.label).strong());
                    }
                }
                ui.label(format!(
                    "{} dictations · median {} · p95 {}",
                    format::count(provider.dictations),
                    ms(provider.median_ms),
                    ms(provider.p95_ms)
                ));
            });
            ui.add_space(theme::GAP);
        }
    });
    ui.add_space(theme::ROW_GAP);
    theme::card(ui, |ui| {
        ui.label(RichText::new("Your cleanup voices").text_style(theme::subheading()));
        // Same bars as the app breakdown: one hue per voice, named above it.
        for (voice, hue) in data.voices.iter().zip(theme::Hue::ALL.into_iter().cycle()) {
            ui.label(format!(
                "{} · {} dictations",
                voice.label,
                format::count(voice.dictations)
            ));
            let share = voice.dictations as f32 / data.period.dictations.max(1) as f32;
            ui.add(
                egui::ProgressBar::new(share)
                    .fill(theme::hue(ui.visuals(), hue))
                    .desired_height(theme::GAP),
            );
        }
    });
}

pub fn lifetime(ui: &mut Ui, s: &Stats) {
    ui.label(format!(
        "{} dictations · {} words · {} captured audio",
        format::count(s.dictations),
        format::count(s.words),
        format::duration(s.audio_ms)
    ));
    let mean = (s.total_ms > 0 && s.dictations > 0).then(|| s.total_ms / s.dictations);
    ui.label(format!(
        "Average release to insert: {} · estimated time saved: {}",
        ms(mean),
        format::duration(format::time_saved_ms(s.words, s.audio_ms))
    ));
}
