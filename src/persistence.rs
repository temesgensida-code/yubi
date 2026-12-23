//! Local JSON persistence for cross-session progress tracking.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::app::{Level, RoundLength, TrainingMode};
use crate::engine::latency::{BigramStat, TimingStat, TransitionClass};
use crate::finger::{Finger, KeyboardLayout, ThumbPreference};

/// Per-key attempt counts and exact substitutions, normalized to the physical base key.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KeyStat {
    pub keystrokes: u64,
    pub errors: u64,
    pub substitutions: HashMap<char, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BigramRecord {
    pub first: char,
    pub second: char,
    pub stat: BigramStat,
}

/// A completed round. Optional fields preserve compatibility with older histories.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub timestamp: u64,
    pub wpm: f64,
    pub finger_accuracy: HashMap<String, f64>,
    #[serde(default)]
    pub session_duration_secs: Option<f64>,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub training_mode: Option<String>,
    #[serde(default)]
    pub round_length: Option<String>,
    #[serde(default)]
    pub overall_accuracy: Option<f64>,
    #[serde(default)]
    pub total_keystrokes: Option<u64>,
    #[serde(default)]
    pub correct_keystrokes: Option<u64>,
    #[serde(default)]
    pub error_count: Option<u64>,
    #[serde(default)]
    pub finger_keystrokes: HashMap<String, u64>,
    #[serde(default)]
    pub finger_errors: HashMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_mistakes: Option<String>,
    #[serde(default)]
    pub avg_iki_ms: Option<f64>,
    #[serde(default)]
    pub consistency_pct: Option<f64>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub raw_wpm: Option<f64>,
    #[serde(default)]
    pub layout: Option<KeyboardLayout>,
    #[serde(default)]
    pub thumb_preference: Option<ThumbPreference>,
    #[serde(default)]
    pub key_stats: HashMap<char, KeyStat>,
    #[serde(default)]
    pub finger_timing: HashMap<Finger, TimingStat>,
    #[serde(default)]
    pub bigrams: Vec<BigramRecord>,
    #[serde(default)]
    pub transitions: HashMap<TransitionClass, TimingStat>,
}

impl SessionSnapshot {
    pub fn accuracy(&self) -> Option<f64> {
        if self.total_keystrokes == Some(0) {
            return None;
        }
        self.overall_accuracy
            .filter(|value| value.is_finite() && (0.0..=100.0).contains(value))
    }

    pub fn matches_layout(&self, layout: KeyboardLayout) -> bool {
        self.layout == Some(layout)
    }
}

pub fn new_session_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

pub fn current_unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// The full persisted history: every session the user has ever completed,
/// in chronological order (oldest first).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UserHistory {
    pub sessions: Vec<SessionSnapshot>,
}

impl UserHistory {
    /// Appends a session and returns `self` for convenient chaining.
    pub fn push(&mut self, snapshot: SessionSnapshot) {
        self.sessions.push(snapshot);
    }

    pub fn best_wpm(&self) -> f64 {
        let measured = self
            .sessions
            .iter()
            .filter(|session| session.raw_wpm.is_some())
            .map(|session| session.wpm)
            .reduce(f64::max);
        measured
            .unwrap_or_else(|| {
                self.sessions
                    .iter()
                    .map(|session| session.wpm)
                    .fold(0.0_f64, f64::max)
            })
            .max(0.0)
    }
}

/// Cross-session app preferences: the Setup screen's chosen `Level` /
/// `TrainingMode` / `RoundLength`, plus whether the user has opted in to
/// progress tracking. Deliberately kept in its own file rather than folded
/// into `UserHistory`, so wiping history doesn't also reset preferences (or
/// vice versa).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub level: Level,
    pub training_mode: TrainingMode,
    pub round_length: RoundLength,
    /// `None` until the user has answered the one-time tracking-consent
    /// prompt; see `app::Mode::Consent`.
    pub track_progress: Option<bool>,
    #[serde(default)]
    pub theme_id: Option<crate::theme::ThemeId>,
    #[serde(default)]
    pub thumb_preference: Option<crate::finger::ThumbPreference>,
    #[serde(default)]
    pub layout: Option<crate::finger::KeyboardLayout>,
    #[serde(default)]
    pub pacer_mode: Option<crate::engine::pacer::PacerMode>,
    #[serde(default)]
    pub practice_domain: Option<crate::app::PracticeDomain>,
    #[serde(default)]
    pub rust_topic: Option<crate::app::RustTopic>,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            level: Level::Beginner,
            training_mode: TrainingMode::FocusWeakest,
            round_length: RoundLength::Words30,
            track_progress: None,
            theme_id: None,
            thumb_preference: None,
            layout: None,
            pacer_mode: None,
            practice_domain: None,
            rust_topic: None,
        }
    }
}

/// Default on-disk location: `<config_dir>/fingertrack/settings.json`.
/// Mirrors `default_history_path`'s fallback for environments with no
/// resolvable OS config dir.
pub fn default_settings_path() -> PathBuf {
    if let Some(mut dir) = dirs::config_dir() {
        dir.push("fingertrack");
        dir.push("settings.json");
        dir
    } else {
        PathBuf::from("./settings.json")
    }
}

/// Loads settings from `path`. A missing file is treated as "first launch"
/// and returns `AppSettings::default()` (which has `track_progress: None`,
/// so the caller knows to show the consent prompt) rather than an error.
pub fn load_settings(path: &Path) -> io::Result<AppSettings> {
    match fs::read_to_string(path) {
        Ok(contents) => {
            let settings: AppSettings = serde_json::from_str(&contents)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            Ok(settings)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(AppSettings::default()),
        Err(e) => Err(e),
    }
}

/// Save preferences atomically and preserve malformed settings before replacing them.
pub fn save_settings(path: &Path, settings: &AppSettings) -> io::Result<()> {
    create_parent(path)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    if let Err(error) = load_settings(path) {
        if error.kind() != io::ErrorKind::InvalidData {
            return Err(error);
        }
        let backup = path.with_extension(format!("corrupt-{}.json", new_session_id()));
        fs::copy(path, backup)?;
    }
    let temp = path.with_extension(format!("{}.tmp", new_session_id()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        serde_json::to_writer_pretty(&mut file, settings).map_err(io::Error::other)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn create_parent(path: &Path) -> io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

/// Default on-disk location: `<config_dir>/fingertrack/history.json`, e.g.
/// `~/.config/fingertrack/history.json` on Linux. Falls back to
/// `./history.json` in the current directory if the OS config dir can't be
/// determined (e.g. some minimal containers).
pub fn default_history_path() -> PathBuf {
    if let Some(mut dir) = dirs::config_dir() {
        dir.push("fingertrack");
        dir.push("history.json");
        dir
    } else {
        PathBuf::from("./history.json")
    }
}

/// Legacy JSON remains readable. New rounds are appended to a separate JSON Lines
/// journal so startup can recover individual records and writes stay constant-sized.
#[derive(Default)]
pub struct HistoryLoad {
    pub history: UserHistory,
    pub warnings: Vec<String>,
}

pub fn journal_path(path: &Path) -> PathBuf {
    path.with_extension("jsonl")
}

pub fn load_history(path: &Path) -> HistoryLoad {
    let mut result = HistoryLoad::default();
    match File::open(path) {
        Ok(file) => match serde_json::from_reader::<_, UserHistory>(BufReader::new(file)) {
            Ok(history) => result.history = history,
            Err(error) => result.warnings.push(format!(
                "Legacy history preserved at {} ({error})",
                path.display()
            )),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => result
            .warnings
            .push(format!("Cannot read {} ({error})", path.display())),
    }
    let journal = journal_path(path);
    let file = match File::open(&journal) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return result,
        Err(error) => {
            result
                .warnings
                .push(format!("Cannot read {} ({error})", journal.display()));
            return result;
        }
    };
    if let Err(error) = file.lock_shared() {
        result
            .warnings
            .push(format!("Cannot lock {} ({error})", journal.display()));
        return result;
    }
    let mut ids: HashSet<String> = result
        .history
        .sessions
        .iter()
        .filter_map(|s| s.id.clone())
        .collect();
    let mut invalid_count = 0;
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else {
            invalid_count += 1;
            continue;
        };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<SessionSnapshot>(&line) {
            Ok(snapshot) => {
                if snapshot.id.as_ref().is_none_or(|id| ids.insert(id.clone())) {
                    result.history.push(snapshot);
                }
            }
            Err(_) => invalid_count += 1,
        }
    }
    if invalid_count > 0 {
        result.warnings.push(format!(
            "{invalid_count} unreadable history records preserved in {}",
            journal.display()
        ));
    }
    result.history.sessions.sort_by_key(|s| s.timestamp);
    result
}

/// Advisory locking serializes appends across processes. Retried records share
/// the same ID, so an interrupted write or sync cannot create duplicate sessions.
pub fn append_session(path: &Path, snapshot: &SessionSnapshot) -> io::Result<()> {
    let journal = journal_path(path);
    create_parent(&journal)?;
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(journal)?;
    file.lock()?;
    let length = file.metadata()?.len();
    if length > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            // Preserve incomplete records from interrupted writes and start a fresh line.
            file.write_all(b"\n")?;
        }
    }
    let mut line = serde_json::to_vec(snapshot).map_err(io::Error::other)?;
    line.push(b'\n');
    file.write_all(&line)?;
    file.sync_data()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_settings_round_length_serde() {
        let settings = AppSettings {
            round_length: RoundLength::Words60,
            ..Default::default()
        };

        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains("\"round_length\":\"Words60\""));

        let deserialized: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.round_length, RoundLength::Words60);
    }

    #[test]
    fn test_legacy_round_length_aliases() {
        let legacy_json = r#"{
            "level": "Beginner",
            "training_mode": "FocusWeakest",
            "round_length": "Short"
        }"#;
        let settings: AppSettings = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(settings.round_length, RoundLength::Words15);

        let legacy_med = r#"{
            "level": "Beginner",
            "training_mode": "FocusWeakest",
            "round_length": "Medium"
        }"#;
        let s2: AppSettings = serde_json::from_str(legacy_med).unwrap();
        assert_eq!(s2.round_length, RoundLength::Words30);

        let legacy_long = r#"{
            "level": "Beginner",
            "training_mode": "FocusWeakest",
            "round_length": "Long"
        }"#;
        let s3: AppSettings = serde_json::from_str(legacy_long).unwrap();
        assert_eq!(s3.round_length, RoundLength::Words50);

        let rl_short: RoundLength = serde_json::from_str("\"Short\"").unwrap();
        assert_eq!(rl_short, RoundLength::Words15);
        let rl_med: RoundLength = serde_json::from_str("\"Medium\"").unwrap();
        assert_eq!(rl_med, RoundLength::Words30);
        let rl_long: RoundLength = serde_json::from_str("\"Long\"").unwrap();
        assert_eq!(rl_long, RoundLength::Words50);
    }
}

#[cfg(test)]
pub mod test_support {
    use super::*;
    pub struct TestDir(pub PathBuf);
    impl TestDir {
        pub fn new() -> Self {
            let path = std::env::temp_dir().join(format!("yubi-test-{}", new_session_id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        pub fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod journal_tests {
    use super::*;
    use test_support::TestDir;

    fn snapshot(wpm: f64) -> SessionSnapshot {
        SessionSnapshot {
            id: Some(new_session_id()),
            timestamp: current_unix_timestamp(),
            wpm,
            ..SessionSnapshot::default()
        }
    }

    #[test]
    fn legacy_and_new_records_coexist() {
        let dir = TestDir::new();
        let path = dir.join("history.json");
        let old = r#"{"sessions":[{"timestamp":1,"wpm":40,"finger_accuracy":{"left_pinky":80}}]}"#;
        fs::write(&path, old).unwrap();
        append_session(&path, &snapshot(60.0)).unwrap();
        let data = load_history(&path);
        assert!(data.warnings.is_empty());
        assert_eq!(data.history.sessions.len(), 2);
        assert_eq!(data.history.sessions[0].accuracy(), None);
        assert_eq!(fs::read_to_string(path).unwrap(), old);
    }

    #[test]
    fn corrupted_records_preserved_and_recovered() {
        let dir = TestDir::new();
        let path = dir.join("history.json");
        let damaged = b"{truncated legacy file";
        fs::write(&path, damaged).unwrap();
        let first = snapshot(50.0);
        append_session(&path, &first).unwrap();
        let journal = journal_path(&path);
        OpenOptions::new()
            .append(true)
            .open(&journal)
            .unwrap()
            .write_all(b"{incomplete")
            .unwrap();
        let second = snapshot(70.0);
        append_session(&path, &second).unwrap();
        append_session(&path, &second).unwrap(); // same ID after a retry
        let data = load_history(&path);
        assert_eq!(data.history.sessions.len(), 2);
        assert_eq!(data.warnings.len(), 2);
        assert_eq!(fs::read(path).unwrap(), damaged);
        assert!(fs::read_to_string(journal)
            .unwrap()
            .contains("{incomplete\n"));
    }

    #[test]
    fn independent_writers_keep_all_sessions() {
        let dir = TestDir::new();
        let path = dir.join("history.json");
        std::thread::scope(|scope| {
            for writer in 0..4 {
                let path = &path;
                scope.spawn(move || {
                    for i in 0..10 {
                        append_session(path, &snapshot((writer * 10 + i) as f64)).unwrap();
                    }
                });
            }
        });
        let loaded = load_history(&path);
        assert!(loaded.warnings.is_empty());
        assert_eq!(loaded.history.sessions.len(), 40);
        let distinct: HashSet<_> = loaded
            .history
            .sessions
            .iter()
            .map(|s| s.wpm as u64)
            .collect();
        assert_eq!(distinct.len(), 40);
    }

    #[test]
    fn malformed_preferences_are_backed_up() {
        let dir = TestDir::new();
        let path = dir.join("settings.json");
        fs::write(&path, "{broken settings").unwrap();
        let settings = AppSettings {
            track_progress: Some(false),
            ..AppSettings::default()
        };
        save_settings(&path, &settings).unwrap();
        assert_eq!(load_settings(&path).unwrap().track_progress, Some(false));
        let backups: Vec<_> = fs::read_dir(&dir.0)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fs::read_to_string(backups[0].path()).unwrap(),
            "{broken settings"
        );
    }
}
