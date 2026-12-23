//! Round scoring from actual character attempts and the current text buffer.

use std::collections::HashMap;

use super::latency::{TimingStat, TransitionClass};
use crate::app::{App, PracticeDomain, TrainingMode};
use crate::finger::unshift_char;
use crate::persistence::{self, BigramRecord, SessionSnapshot};

#[derive(Debug, Clone)]
pub struct RoundSummary {
    pub net_wpm: f64,
    pub raw_wpm: f64,
    pub accuracy_pct: Option<f64>,
    pub consistency_pct: Option<f64>,
    pub duration_secs: f64,
    pub total_keystrokes: u64,
    pub errors: u64,
    pub velocity_timeline: Vec<(f64, f64)>,
    pub error_points: Vec<(f64, f64)>,
    pub slowest_bigrams: Vec<((char, char), f64)>,
    pub mistake_counts: Vec<((char, char), u64)>,
    pub transitions: HashMap<TransitionClass, TimingStat>,
}

pub fn wpm(characters: usize, seconds: f64) -> f64 {
    if seconds > 0.0 {
        characters as f64 * 12.0 / seconds
    } else {
        0.0
    }
}

pub fn measure(app: &App, duration_secs: f64) -> (RoundSummary, SessionSnapshot) {
    let logs = &app.latency_engine.logs;
    let total = logs.len() as u64;
    let correct = logs.iter().filter(|log| log.expected == log.actual).count() as u64;
    let accuracy = (total > 0).then(|| correct as f64 / total as f64 * 100.0);
    let net_wpm = wpm(app.correct_characters(), duration_secs);
    let raw_wpm = wpm(logs.len(), duration_secs);
    let consistency = app.latency_engine.round_consistency_pct();
    let mut snapshot = SessionSnapshot {
        id: Some(persistence::new_session_id()),
        timestamp: persistence::current_unix_timestamp(),
        wpm: net_wpm,
        raw_wpm: Some(raw_wpm),
        level: Some(format!("{:?}", app.level)),
        training_mode: Some(match app.practice_domain {
            PracticeDomain::RustCode => format!("Rust: {}", app.rust_topic.short_name()),
            PracticeDomain::NaturalLanguage => match app.training_mode {
                TrainingMode::FocusWeakest => "Targeted".into(),
                TrainingMode::Random => "Random".into(),
                TrainingMode::BigramLadder => "Bigram Ladder".into(),
                TrainingMode::CodeMode => "Code Syntax".into(),
            },
        }),
        round_length: Some(app.round_length.label().into()),
        layout: Some(app.layout),
        thumb_preference: Some(app.thumb_preference),
        session_duration_secs: Some(duration_secs),
        overall_accuracy: accuracy,
        total_keystrokes: Some(total),
        correct_keystrokes: Some(correct),
        error_count: Some(total - correct),
        avg_iki_ms: app.latency_engine.avg_iki_ms(),
        consistency_pct: consistency,
        bigrams: app
            .latency_engine
            .bigram_latencies
            .iter()
            .map(|(&(first, second), stat)| BigramRecord {
                first,
                second,
                stat: stat.clone(),
            })
            .collect(),
        ..SessionSnapshot::default()
    };
    let mut mistakes = HashMap::new();
    // Keep a bounded chart representation even for long correction-heavy rounds.
    let step = logs.len().div_ceil(512).max(1);
    let mut velocity_timeline = vec![(0.0, 0.0)];
    let mut error_points = Vec::new();
    let mut error_bucket = None;
    for (index, log) in logs.iter().enumerate() {
        let incorrect = log.expected != log.actual;
        let key = snapshot
            .key_stats
            .entry(unshift_char(log.expected).0)
            .or_default();
        key.keystrokes += 1;
        if incorrect {
            key.errors += 1;
            *key.substitutions.entry(log.actual).or_default() += 1;
            *mistakes.entry((log.expected, log.actual)).or_insert(0u64) += 1;
        }
        if let Some(finger) = log.finger {
            *snapshot
                .finger_keystrokes
                .entry(finger.as_key().into())
                .or_default() += 1;
            if incorrect {
                *snapshot
                    .finger_errors
                    .entry(finger.as_key().into())
                    .or_default() += 1;
            }
            if log.iki_ms > 0 && !incorrect {
                snapshot
                    .finger_timing
                    .entry(finger)
                    .or_default()
                    .record(log.iki_ms);
            }
        }
        if let Some(class) = log.transition {
            snapshot
                .transitions
                .entry(class)
                .or_default()
                .record(log.iki_ms);
        }
        let start = index.saturating_sub(4);
        let elapsed = (log.timestamp_ms - logs[start].timestamp_ms) as f64 / 1000.0;
        let time = log.timestamp_ms as f64 / 1000.0;
        let speed = if elapsed > 0.0 {
            wpm(index - start, elapsed)
        } else {
            wpm(index + 1, time)
        };
        if incorrect {
            error_bucket = Some((time, speed));
        }
        if index % step == 0 || index + 1 == logs.len() {
            velocity_timeline.push((time, speed));
            if let Some(point) = error_bucket.take() {
                error_points.push(point);
            }
        }
    }
    for (finger, &count) in &snapshot.finger_keystrokes {
        let errors = snapshot.finger_errors.get(finger).copied().unwrap_or(0);
        snapshot.finger_accuracy.insert(
            finger.clone(),
            count.saturating_sub(errors) as f64 / count as f64 * 100.0,
        );
    }
    let mut mistake_counts: Vec<_> = mistakes.into_iter().collect();
    mistake_counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let summary = RoundSummary {
        net_wpm,
        raw_wpm,
        accuracy_pct: accuracy,
        consistency_pct: consistency,
        duration_secs,
        total_keystrokes: total,
        errors: total - correct,
        velocity_timeline,
        error_points,
        slowest_bigrams: app.latency_engine.slowest_bigrams(5),
        mistake_counts,
        transitions: snapshot.transitions.clone(),
    };
    (summary, snapshot)
}
