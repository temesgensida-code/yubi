//! Keystroke Inter-Key Interval (IKI) measurement and cadence analysis engine.
//!
//! Provides monotonic keystroke latency tracking, rolling cadence consistency (CV),
//! biomechanical transition classification, and bigram hesitation matrix tracking.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use crate::finger::Finger;
#[cfg(test)]
use crate::finger::TypingEngine;

/// Biomechanical classification of a two-key transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TransitionClass {
    /// Alternating hands (e.g. Left -> Right). Typically lowest latency.
    AlternatingHands,
    /// Same hand, different fingers (finger roll).
    SameHandRoll,
    /// Same physical finger typing consecutive keys (e.g. 'c' -> 'e').
    SameFingerLeap,
    /// Involves pinky or ring fingers on awkward reaches.
    WeakFinger,
}

impl TransitionClass {
    pub fn label(self) -> &'static str {
        match self {
            Self::AlternatingHands => "Alternating",
            Self::SameHandRoll => "Same hand",
            Self::SameFingerLeap => "Same finger",
            Self::WeakFinger => "Weak finger",
        }
    }
}

fn classify_fingers(a: Finger, b: Finger) -> TransitionClass {
    if a.is_left_hand() != b.is_left_hand() {
        TransitionClass::AlternatingHands
    } else if a == b {
        TransitionClass::SameFingerLeap
    } else if [a, b].iter().any(|f| {
        matches!(
            f,
            Finger::LeftPinky | Finger::RightPinky | Finger::LeftRing | Finger::RightRing
        )
    }) {
        TransitionClass::WeakFinger
    } else {
        TransitionClass::SameHandRoll
    }
}

#[cfg(test)]
fn classify_transition(c1: char, c2: char, engine: &TypingEngine) -> TransitionClass {
    classify_fingers(
        engine.finger_for(c1).unwrap(),
        engine.finger_for(c2).unwrap(),
    )
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TimingStat {
    pub count: u64,
    pub total_ms: u64,
}

impl TimingStat {
    pub fn record(&mut self, ms: u64) {
        self.count += 1;
        self.total_ms += ms;
    }
    pub fn merge(&mut self, other: &Self) {
        self.count += other.count;
        self.total_ms += other.total_ms;
    }
    pub fn average(&self) -> Option<f64> {
        (self.count > 0).then(|| self.total_ms as f64 / self.count as f64)
    }
}

/// Cumulative latency and error stats for a specific bigram transition (c1 -> c2).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BigramStat {
    pub total_occurrences: u64,
    pub total_latency_ms: u64,
    pub error_count: u64,
}

impl BigramStat {
    pub fn avg_latency_ms(&self) -> f64 {
        if self.total_occurrences == 0 {
            0.0
        } else {
            self.total_latency_ms as f64 / self.total_occurrences as f64
        }
    }
}

/// Rolling cadence tracker computing rhythm consistency across a sliding window of IKIs.
#[derive(Debug, Clone)]
pub struct CadenceTracker {
    pub window_size: usize,
    pub window: VecDeque<u64>,
}

impl Default for CadenceTracker {
    fn default() -> Self {
        Self::new(15)
    }
}

impl CadenceTracker {
    pub fn new(window_size: usize) -> Self {
        Self {
            window_size,
            window: VecDeque::with_capacity(window_size),
        }
    }

    pub fn record_iki(&mut self, iki_ms: u64) {
        if iki_ms == 0 {
            return;
        }
        if self.window.len() >= self.window_size {
            self.window.pop_front();
        }
        self.window.push_back(iki_ms);
    }

    pub fn reset(&mut self) {
        self.window.clear();
    }

    pub fn mean_iki(&self) -> f64 {
        if self.window.is_empty() {
            return 0.0;
        }
        let sum: u64 = self.window.iter().sum();
        sum as f64 / self.window.len() as f64
    }

    pub fn std_dev(&self) -> f64 {
        if self.window.len() < 2 {
            return 0.0;
        }
        let mean = self.mean_iki();
        let variance = self
            .window
            .iter()
            .map(|&x| {
                let diff = x as f64 - mean;
                diff * diff
            })
            .sum::<f64>()
            / self.window.len() as f64;
        variance.sqrt()
    }

    pub fn coefficient_of_variation(&self) -> f64 {
        let mean = self.mean_iki();
        if mean <= 0.0 {
            0.0
        } else {
            self.std_dev() / mean
        }
    }

    pub fn consistency_pct(&self) -> Option<f64> {
        if self.window.len() < 3 {
            return None;
        }
        let cv = self.coefficient_of_variation();
        let penalty = (cv * 1.25).min(1.0);
        let score = 100.0 * (1.0 - penalty);
        Some(score.clamp(0.0, 100.0))
    }
}

/// Individual keystroke timing log with inter-key interval in milliseconds.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct KeystrokeLog {
    pub expected: char,
    pub actual: char,
    pub timestamp_ms: u64,
    pub iki_ms: u64,
    pub finger: Option<Finger>,
    pub transition: Option<TransitionClass>,
}

/// Complete keystroke latency and bigram hesitation engine.
#[derive(Debug, Clone)]
pub struct LatencyEngine {
    pub last_keystroke_at: Option<Instant>,
    pub session_start: Instant,
    pub cadence: CadenceTracker,
    pub bigram_latencies: HashMap<(char, char), BigramStat>,
    pub logs: Vec<KeystrokeLog>,
    pub errors: usize,
}

impl Default for LatencyEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl LatencyEngine {
    pub fn new() -> Self {
        Self {
            last_keystroke_at: None,
            session_start: Instant::now(),
            cadence: CadenceTracker::default(),
            bigram_latencies: HashMap::new(),
            logs: Vec::new(),
            errors: 0,
        }
    }

    pub fn reset(&mut self, now: Instant) {
        self.last_keystroke_at = None;
        self.session_start = now;
        self.cadence.reset();
        self.logs.clear();
        self.logs.shrink_to(4096);
        self.errors = 0;
        self.bigram_latencies.clear();
    }

    pub fn break_transition(&mut self) {
        self.last_keystroke_at = None;
    }

    pub fn record_keystroke(
        &mut self,
        expected: char,
        actual: char,
        finger: Option<Finger>,
        now: Instant,
    ) {
        let interval = self
            .last_keystroke_at
            .map(|previous| now.saturating_duration_since(previous));
        let iki_ms = interval.map_or(0, |dt| (dt.as_millis() as u64).max(1));
        let previous = self.last_keystroke_at.and(self.logs.last());
        let transition = previous
            .filter(|log| log.actual == log.expected && actual == expected)
            .and_then(|log| log.finger.zip(finger))
            .map(|(a, b)| classify_fingers(a, b));
        if iki_ms > 0 {
            self.cadence.record_iki(iki_ms);
            if let Some(prev) = previous.filter(|log| log.expected == log.actual) {
                let stat = self
                    .bigram_latencies
                    .entry((prev.expected, expected))
                    .or_default();
                stat.total_occurrences += 1;
                stat.total_latency_ms += iki_ms;
                if expected != actual {
                    stat.error_count += 1;
                }
            }
        }
        self.last_keystroke_at = Some(now);
        if expected != actual {
            self.errors += 1;
        }
        self.logs.push(KeystrokeLog {
            expected,
            actual,
            finger,
            transition,
            timestamp_ms: now
                .saturating_duration_since(self.session_start)
                .as_millis() as u64,
            iki_ms,
        });
    }

    /// Returns the top slowest bigrams (minimum 2 occurrences) sorted descending by average latency.
    #[allow(dead_code)]
    pub fn slowest_bigrams(&self, limit: usize) -> Vec<((char, char), f64)> {
        rank_bigrams(&self.bigram_latencies, limit)
    }

    /// Average IKI across recorded keystrokes with non-zero latency.
    pub fn avg_iki_ms(&self) -> Option<f64> {
        let mut stat = TimingStat::default();
        for log in &self.logs {
            if log.iki_ms > 0 {
                stat.record(log.iki_ms);
            }
        }
        stat.average()
    }

    pub fn round_consistency_pct(&self) -> Option<f64> {
        let mut count = 0.0;
        let mut mean = 0.0;
        let mut sum_squares = 0.0;
        for ms in self.logs.iter().map(|log| log.iki_ms).filter(|&ms| ms > 0) {
            count += 1.0;
            let delta = ms as f64 - mean;
            mean += delta / count;
            sum_squares += delta * (ms as f64 - mean);
        }
        if count < 3.0 || mean <= 0.0 {
            return None;
        }
        let cv = (sum_squares / count).max(0.0).sqrt() / mean;
        Some((100.0 * (1.0 - (cv * 1.25).min(1.0))).clamp(0.0, 100.0))
    }

    /// Median IKI across recorded keystrokes with non-zero latency.
    #[allow(dead_code)]
    pub fn median_iki(&self) -> f64 {
        let mut ikis: Vec<u64> = self
            .logs
            .iter()
            .map(|l| l.iki_ms)
            .filter(|&ms| ms > 0)
            .collect();
        if ikis.is_empty() {
            return 0.0;
        }
        ikis.sort_unstable();
        let mid = ikis.len() / 2;
        if ikis.len().is_multiple_of(2) {
            (ikis[mid - 1] + ikis[mid]) as f64 / 2.0
        } else {
            ikis[mid] as f64
        }
    }
}

pub type RankedBigrams = Vec<((char, char), f64)>;

pub fn rank_bigrams(stats: &HashMap<(char, char), BigramStat>, limit: usize) -> RankedBigrams {
    let mut list: Vec<_> = stats
        .iter()
        .filter(|(_, stat)| stat.total_occurrences >= 2)
        .map(|(bigram, stat)| (*bigram, stat.avg_latency_ms()))
        .collect();
    list.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.truncate(limit);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cadence_tracker_constant_interval() {
        let mut tracker = CadenceTracker::new(10);
        for _ in 0..10 {
            tracker.record_iki(100);
        }
        assert!((tracker.mean_iki() - 100.0).abs() < 1e-6);
        assert!((tracker.std_dev() - 0.0).abs() < 1e-6);
        assert!((tracker.consistency_pct().unwrap() - 100.0).abs() < 1e-6);
    }

    #[test]
    fn test_cadence_tracker_high_jitter() {
        let mut tracker = CadenceTracker::new(10);
        for i in 0..10 {
            tracker.record_iki(if i % 2 == 0 { 50 } else { 400 });
        }
        assert!(tracker.consistency_pct().unwrap() < 70.0);
    }

    #[test]
    fn test_latency_engine_records_bigrams() {
        let mut engine = LatencyEngine::new();
        engine.record_keystroke('t', 't', None, Instant::now());
        engine.record_keystroke('h', 'h', None, Instant::now());
        engine.record_keystroke('e', 'e', None, Instant::now());
        engine.record_keystroke('t', 't', None, Instant::now());
        engine.record_keystroke('h', 'h', None, Instant::now());

        assert_eq!(engine.logs.len(), 5);
        let slowest = engine.slowest_bigrams(5);
        assert_eq!(slowest.len(), 1); // ('t', 'h') has 2 occurrences
        assert_eq!(slowest[0].0, ('t', 'h'));
    }

    #[test]
    fn test_transition_classification() {
        let typing_engine = TypingEngine::new();
        // 'f' (LeftIndex) -> 'j' (RightIndex) => Alternating
        assert_eq!(
            classify_transition('f', 'j', &typing_engine),
            TransitionClass::AlternatingHands
        );
        // 'c' (LeftMiddle) -> 'e' (LeftMiddle) => SameFingerLeap
        assert_eq!(
            classify_transition('c', 'e', &typing_engine),
            TransitionClass::SameFingerLeap
        );
        // 'a' (LeftPinky) -> 's' (LeftRing) => WeakFinger
        assert_eq!(
            classify_transition('a', 's', &typing_engine),
            TransitionClass::WeakFinger
        );
        // 'd' (LeftMiddle) -> 'f' (LeftIndex) => SameHandRoll
        assert_eq!(
            classify_transition('d', 'f', &typing_engine),
            TransitionClass::SameHandRoll
        );
    }

    #[test]
    fn test_median_and_avg_iki() {
        let mut engine = LatencyEngine::new();
        engine.logs.push(KeystrokeLog {
            expected: 'a',
            actual: 'a',
            timestamp_ms: 0,
            iki_ms: 0,
            finger: None,
            transition: None,
        });
        engine.logs.push(KeystrokeLog {
            expected: 'b',
            actual: 'b',
            timestamp_ms: 100,
            iki_ms: 100,
            finger: None,
            transition: None,
        });
        engine.logs.push(KeystrokeLog {
            expected: 'c',
            actual: 'c',
            timestamp_ms: 300,
            iki_ms: 200,
            finger: None,
            transition: None,
        });
        engine.logs.push(KeystrokeLog {
            expected: 'd',
            actual: 'd',
            timestamp_ms: 600,
            iki_ms: 300,
            finger: None,
            transition: None,
        });

        assert_eq!(engine.avg_iki_ms(), Some(200.0));
        assert_eq!(engine.median_iki(), 200.0);
    }
}
