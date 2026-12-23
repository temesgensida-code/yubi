//! Application state.
//!
//! Owns setup, round lifecycle, preferences, and historical navigation.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::widgets::TableState;
use serde::{Deserialize, Serialize};

use crate::engine::latency::{rank_bigrams, BigramStat, LatencyEngine, RankedBigrams};
use crate::engine::pacer::{GhostPacer, PacerMode};
use crate::engine::round::{self, RoundSummary};
use crate::finger::{heatmap_rows, Finger, KeyboardLayout, ThumbPreference, TypingEngine};
use crate::generator;
use crate::paragraphs;
use crate::persistence::{self, AppSettings, SessionSnapshot, UserHistory};
use crate::theme::{self, Theme, ThemeId};

/// How long a wrong keystroke stays "flash" red before settling to a
/// duller, permanent red.
pub const ERROR_FLASH_DURATION: Duration = Duration::from_millis(350);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// One-time prompt (shown only while `track_progress` has never been
    /// answered) asking whether to save session history to disk at all.
    Consent,
    Setup,
    Typing,
    Debrief,
    Dashboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Beginner,
    Intermediate,
    Advanced,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Beginner, Level::Intermediate, Level::Advanced];

    pub fn label(&self) -> &'static str {
        match self {
            Level::Beginner => "Beginner — short words",
            Level::Intermediate => "Intermediate — short paragraph",
            Level::Advanced => "Advanced — full paragraph",
        }
    }

    fn index(&self) -> usize {
        Level::ALL.iter().position(|l| l == self).unwrap_or(0)
    }

    pub fn next(&self) -> Level {
        Level::ALL[(self.index() + 1) % Level::ALL.len()]
    }

    pub fn prev(&self) -> Level {
        Level::ALL[(self.index() + Level::ALL.len() - 1) % Level::ALL.len()]
    }

    pub fn label_for_domain(&self, domain: PracticeDomain) -> &'static str {
        match domain {
            PracticeDomain::NaturalLanguage => self.label(),
            PracticeDomain::RustCode => match self {
                Level::Beginner => "Beginner — basic syntax & bindings",
                Level::Intermediate => "Intermediate — patterns & combinators",
                Level::Advanced => "Advanced — lifetimes, async & macros",
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PracticeDomain {
    #[default]
    NaturalLanguage,
    RustCode,
}

impl PracticeDomain {
    #[allow(dead_code)]
    pub const ALL: [PracticeDomain; 2] =
        [PracticeDomain::NaturalLanguage, PracticeDomain::RustCode];

    pub fn label(&self) -> &'static str {
        match self {
            PracticeDomain::NaturalLanguage => "Natural Language — Paragraphs",
            PracticeDomain::RustCode => "Rust Code — Programming Syntax",
        }
    }

    pub fn next(&self) -> PracticeDomain {
        match self {
            PracticeDomain::NaturalLanguage => PracticeDomain::RustCode,
            PracticeDomain::RustCode => PracticeDomain::NaturalLanguage,
        }
    }

    pub fn prev(&self) -> PracticeDomain {
        self.next()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RustTopic {
    #[default]
    All,
    OwnershipLifetimes,
    SmartPointers,
    Collections,
    PatternMatching,
    ErrorHandling,
    TraitsGenerics,
    IteratorsClosures,
    AsyncMacros,
}

impl RustTopic {
    pub const ALL: [RustTopic; 9] = [
        RustTopic::All,
        RustTopic::OwnershipLifetimes,
        RustTopic::SmartPointers,
        RustTopic::Collections,
        RustTopic::PatternMatching,
        RustTopic::ErrorHandling,
        RustTopic::TraitsGenerics,
        RustTopic::IteratorsClosures,
        RustTopic::AsyncMacros,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            RustTopic::All => "All Topics (Comprehensive Mixed)",
            RustTopic::OwnershipLifetimes => "1. Ownership, Borrowing & Lifetimes",
            RustTopic::SmartPointers => "2. Smart Pointers & Interior Mutability",
            RustTopic::Collections => "3. Data Structures & Collections",
            RustTopic::PatternMatching => "4. Pattern Matching & Control Flow",
            RustTopic::ErrorHandling => "5. Error Handling (Result & Option)",
            RustTopic::TraitsGenerics => "6. Traits, Generics & Bounds",
            RustTopic::IteratorsClosures => "7. Iterators & Closures",
            RustTopic::AsyncMacros => "8. Async, Concurrency & Macros",
        }
    }

    pub fn short_name(&self) -> &'static str {
        match self {
            RustTopic::All => "All",
            RustTopic::OwnershipLifetimes => "Lifetimes",
            RustTopic::SmartPointers => "Pointers",
            RustTopic::Collections => "Collections",
            RustTopic::PatternMatching => "Patterns",
            RustTopic::ErrorHandling => "Errors",
            RustTopic::TraitsGenerics => "Traits",
            RustTopic::IteratorsClosures => "Iterators",
            RustTopic::AsyncMacros => "Async/Macros",
        }
    }

    fn index(&self) -> usize {
        RustTopic::ALL.iter().position(|t| t == self).unwrap_or(0)
    }

    pub fn next(&self) -> RustTopic {
        RustTopic::ALL[(self.index() + 1) % RustTopic::ALL.len()]
    }

    pub fn prev(&self) -> RustTopic {
        RustTopic::ALL[(self.index() + RustTopic::ALL.len() - 1) % RustTopic::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrainingMode {
    FocusWeakest,
    Random,
    BigramLadder,
    CodeMode,
}

impl TrainingMode {
    pub const ALL: [TrainingMode; 4] = [
        TrainingMode::FocusWeakest,
        TrainingMode::Random,
        TrainingMode::BigramLadder,
        TrainingMode::CodeMode,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            TrainingMode::FocusWeakest => "Target weakest finger",
            TrainingMode::Random => "Random distribution",
            TrainingMode::BigramLadder => "Bigram hesitation ladder",
            TrainingMode::CodeMode => "Developer syntax mode",
        }
    }

    fn index(&self) -> usize {
        TrainingMode::ALL
            .iter()
            .position(|m| m == self)
            .unwrap_or(0)
    }

    pub fn next(&self) -> TrainingMode {
        TrainingMode::ALL[(self.index() + 1) % TrainingMode::ALL.len()]
    }

    pub fn prev(&self) -> TrainingMode {
        TrainingMode::ALL[(self.index() + TrainingMode::ALL.len() - 1) % TrainingMode::ALL.len()]
    }

    #[allow(dead_code)]
    pub fn toggle(&self) -> TrainingMode {
        self.next()
    }
}

/// How long a round's practice text is, in whole words. Applies uniformly
/// across every `Level`: it's the knob for "how much text", while `Level`
/// stays the knob for "how simple/complex the text is" (Beginner strips
/// punctuation and lowercases; Intermediate/Advanced keep the paragraph
/// bank's natural casing and punctuation). The two settings are stored and
/// changed independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RoundLength {
    Burst5,
    Words10,
    #[serde(alias = "Short")]
    Words15,
    Words20,
    #[default]
    #[serde(alias = "Medium")]
    Words30,
    Words40,
    #[serde(alias = "Long")]
    Words50,
    Words60,
    Sprint15,
    Sprint30,
    Sprint60,
}

impl RoundLength {
    pub const ALL: [RoundLength; 11] = [
        RoundLength::Burst5,
        RoundLength::Words10,
        RoundLength::Words15,
        RoundLength::Words20,
        RoundLength::Words30,
        RoundLength::Words40,
        RoundLength::Words50,
        RoundLength::Words60,
        RoundLength::Sprint15,
        RoundLength::Sprint30,
        RoundLength::Sprint60,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            RoundLength::Burst5 => "Burst — 5 words",
            RoundLength::Words10 => "Quick — 10 words",
            RoundLength::Words15 => "Short — 15 words",
            RoundLength::Words20 => "Standard — 20 words",
            RoundLength::Words30 => "Medium — 30 words",
            RoundLength::Words40 => "Extended — 40 words",
            RoundLength::Words50 => "Long — 50 words",
            RoundLength::Words60 => "Full — 60 words",
            RoundLength::Sprint15 => "Sprint — 15 seconds",
            RoundLength::Sprint30 => "Sprint — 30 seconds",
            RoundLength::Sprint60 => "Sprint — 60 seconds",
        }
    }

    /// Target word count fed to the generator (Beginner) or used to cap the
    /// paragraph bank text (Intermediate/Advanced).
    pub fn word_count(&self) -> usize {
        match self {
            RoundLength::Burst5 => 5,
            RoundLength::Words10 => 10,
            RoundLength::Words15 => 15,
            RoundLength::Words20 => 20,
            RoundLength::Words30 => 30,
            RoundLength::Words40 => 40,
            RoundLength::Words50 => 50,
            RoundLength::Words60 => 60,
            RoundLength::Sprint15 => 30,
            RoundLength::Sprint30 => 60,
            RoundLength::Sprint60 => 100,
        }
    }

    /// Fixed time limit in seconds for timed sprints, or `None` for word rounds.
    pub fn timed_duration_secs(&self) -> Option<f64> {
        match self {
            RoundLength::Sprint15 => Some(15.0),
            RoundLength::Sprint30 => Some(30.0),
            RoundLength::Sprint60 => Some(60.0),
            _ => None,
        }
    }

    pub fn is_timed_sprint(&self) -> bool {
        self.timed_duration_secs().is_some()
    }

    fn index(&self) -> usize {
        RoundLength::ALL.iter().position(|l| l == self).unwrap_or(0)
    }

    pub fn next(&self) -> RoundLength {
        RoundLength::ALL[(self.index() + 1) % RoundLength::ALL.len()]
    }

    pub fn prev(&self) -> RoundLength {
        RoundLength::ALL[(self.index() + RoundLength::ALL.len() - 1) % RoundLength::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SetupField {
    #[default]
    Domain,
    TopicOrTraining,
    Level,
    Length,
    Layout,
    Thumb,
    Pacer,
}

impl SetupField {
    pub const ALL: [SetupField; 7] = [
        SetupField::Domain,
        SetupField::TopicOrTraining,
        SetupField::Level,
        SetupField::Length,
        SetupField::Layout,
        SetupField::Thumb,
        SetupField::Pacer,
    ];

    pub fn next(&self) -> SetupField {
        let idx = SetupField::ALL.iter().position(|f| f == self).unwrap_or(0);
        SetupField::ALL[(idx + 1) % SetupField::ALL.len()]
    }

    pub fn prev(&self) -> SetupField {
        let idx = SetupField::ALL.iter().position(|f| f == self).unwrap_or(0);
        SetupField::ALL[(idx + SetupField::ALL.len() - 1) % SetupField::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimeFilter {
    #[default]
    All,
    Last7Days,
    Last30Days,
}

impl TimeFilter {
    pub const ALL: [TimeFilter; 3] = [
        TimeFilter::All,
        TimeFilter::Last7Days,
        TimeFilter::Last30Days,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            TimeFilter::All => "All",
            TimeFilter::Last7Days => "7d",
            TimeFilter::Last30Days => "30d",
        }
    }

    pub fn next(&self) -> TimeFilter {
        let idx = TimeFilter::ALL.iter().position(|f| f == self).unwrap_or(0);
        TimeFilter::ALL[(idx + 1) % TimeFilter::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LevelFilter {
    #[default]
    All,
    Beginner,
    Intermediate,
    Advanced,
}

impl LevelFilter {
    pub const ALL: [LevelFilter; 4] = [
        LevelFilter::All,
        LevelFilter::Beginner,
        LevelFilter::Intermediate,
        LevelFilter::Advanced,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            LevelFilter::All => "All",
            LevelFilter::Beginner => "Beginner",
            LevelFilter::Intermediate => "Intermediate",
            LevelFilter::Advanced => "Advanced",
        }
    }

    pub fn next(&self) -> LevelFilter {
        let idx = LevelFilter::ALL.iter().position(|f| f == self).unwrap_or(0);
        LevelFilter::ALL[(idx + 1) % LevelFilter::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModeFilter {
    #[default]
    All,
    Targeted,
    Random,
    BigramLadder,
    CodeSyntax,
    RustCode,
}

impl ModeFilter {
    pub const ALL: [ModeFilter; 6] = [
        ModeFilter::All,
        ModeFilter::Targeted,
        ModeFilter::Random,
        ModeFilter::BigramLadder,
        ModeFilter::CodeSyntax,
        ModeFilter::RustCode,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            ModeFilter::All => "All",
            ModeFilter::Targeted => "Targeted",
            ModeFilter::Random => "Random",
            ModeFilter::BigramLadder => "Bigram Ladder",
            ModeFilter::CodeSyntax => "Code Syntax",
            ModeFilter::RustCode => "Rust Code",
        }
    }

    pub fn next(&self) -> ModeFilter {
        let idx = ModeFilter::ALL.iter().position(|f| f == self).unwrap_or(0);
        ModeFilter::ALL[(idx + 1) % ModeFilter::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeatmapMode {
    #[default]
    FingerAccuracy,
    KeyErrors,
    KeystrokeLoad,
}

impl HeatmapMode {
    pub const ALL: [HeatmapMode; 3] = [
        HeatmapMode::FingerAccuracy,
        HeatmapMode::KeyErrors,
        HeatmapMode::KeystrokeLoad,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            HeatmapMode::FingerAccuracy => "Key Accuracy",
            HeatmapMode::KeyErrors => "Key Errors",
            HeatmapMode::KeystrokeLoad => "Keystroke Load",
        }
    }

    pub fn next(&self) -> HeatmapMode {
        let idx = HeatmapMode::ALL.iter().position(|m| m == self).unwrap_or(0);
        HeatmapMode::ALL[(idx + 1) % HeatmapMode::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DashboardTab {
    #[default]
    Trends, // [1] Trends & Progress
    KeyboardHeatmap, // [2] Keyboard Heatmap
    FingerLoad,      // [3] Finger Load
    LevelComparison, // [4] Level Comparison
    SessionHistory,  // [5] Session History
}

impl DashboardTab {
    pub const ALL: [DashboardTab; 5] = [
        DashboardTab::Trends,
        DashboardTab::KeyboardHeatmap,
        DashboardTab::FingerLoad,
        DashboardTab::LevelComparison,
        DashboardTab::SessionHistory,
    ];

    pub fn index(&self) -> usize {
        DashboardTab::ALL
            .iter()
            .position(|t| t == self)
            .unwrap_or(0)
    }

    pub fn next(&self) -> DashboardTab {
        DashboardTab::ALL[(self.index() + 1) % DashboardTab::ALL.len()]
    }

    pub fn prev(&self) -> DashboardTab {
        DashboardTab::ALL[(self.index() + DashboardTab::ALL.len() - 1) % DashboardTab::ALL.len()]
    }
}

#[derive(Debug, Clone)]
pub struct FilteredSummary {
    pub count: usize,
    pub total_count: usize,
    pub legacy_count: usize,
    pub avg_wpm: f64,
    pub peak_wpm: f64,
    pub avg_accuracy: Option<f64>,
    pub total_keystrokes: u64,
    pub total_errors: u64,
    pub streak_90: usize,
}

/// One committed character in the typing buffer. Remembers whether it was
/// correct *and* when it was typed, so the UI can show a brief "flash" on
/// a fresh mistake before it settles into a duller, permanent error color.
#[derive(Debug, Clone, Copy)]
pub struct TypedChar {
    pub expected: char,
    pub actual: char,
    pub at: Instant,
    pub automatic: bool,
}

impl TypedChar {
    pub fn is_correct(&self) -> bool {
        self.expected == self.actual
    }
}

pub struct App {
    pub engine: TypingEngine,
    pub latency_engine: LatencyEngine,
    adaptive_bigrams: RankedBigrams,
    pub history: UserHistory,
    pub history_path: PathBuf,
    pub settings_path: Option<PathBuf>,
    pending_sessions: VecDeque<SessionSnapshot>,
    pub history_warning: Option<String>,
    pub history_error: Option<String>,
    pub settings_error: Option<String>,

    pub mode: Mode,
    pub should_quit: bool,

    pub level: Level,
    pub training_mode: TrainingMode,
    pub round_length: RoundLength,
    pub layout: KeyboardLayout,
    pub thumb_preference: ThumbPreference,
    pub ghost_pacer: GhostPacer,
    pub practice_domain: PracticeDomain,
    pub rust_topic: RustTopic,
    pub setup_focus: SetupField,

    /// `None` until the user answers the one-time consent prompt (see
    /// `Mode::Consent`). `Some(true)` means sessions are appended to
    /// `history` and saved to disk; `Some(false)` means rounds still work
    /// (live stats, dashboard) but nothing is written to disk.
    pub track_progress: Option<bool>,

    pub target: Vec<char>,
    pub typed: Vec<TypedChar>,
    pub session_start: Instant,
    initial_target_len: usize,
    pub dashboard_tab: DashboardTab,
    pub time_filter: TimeFilter,
    pub level_filter: LevelFilter,
    pub mode_filter: ModeFilter,
    pub layout_filter: Option<KeyboardLayout>,
    pub heatmap_mode: HeatmapMode,
    pub selected_heatmap_key: char,
    pub history_table_state: TableState,
    pub history_page_size: usize,
    pub status_message: Option<String>,
    pub theme_id: ThemeId,
    pub keyboard_state: crate::ui::keyboard_live::LiveKeyboardState,
    last_tick_at: Instant,
    pub last_round_summary: Option<RoundSummary>,
}

impl App {
    pub fn new() -> Self {
        let history_path = persistence::default_history_path();
        let settings_path = persistence::default_settings_path();
        let (settings, settings_error) = match persistence::load_settings(&settings_path) {
            Ok(settings) => (settings, None),
            Err(error) => (
                AppSettings::default(),
                Some(format!("Settings load failed: {error}")),
            ),
        };
        let loaded = persistence::load_history(&history_path);
        let history_warning = (!loaded.warnings.is_empty()).then(|| loaded.warnings.join(" • "));
        let mut app = Self::from_state(settings, loaded.history, history_path, Some(settings_path));
        app.history_warning = history_warning;
        app.settings_error = settings_error;
        app
    }

    #[cfg(test)]
    pub fn new_test() -> Self {
        let settings = AppSettings {
            track_progress: Some(false),
            ..AppSettings::default()
        };
        Self::from_state(
            settings,
            UserHistory::default(),
            std::env::temp_dir().join(format!("yubi-test-{}.json", persistence::new_session_id())),
            None,
        )
    }

    fn from_state(
        settings: AppSettings,
        history: UserHistory,
        history_path: PathBuf,
        settings_path: Option<PathBuf>,
    ) -> Self {
        let layout = settings.layout.unwrap_or_default();
        let thumb_preference = settings.thumb_preference.unwrap_or_default();
        let engine = TypingEngine::new_with_options(layout, thumb_preference);

        let pacer_mode = settings.pacer_mode.unwrap_or_default();
        let target_wpm = match pacer_mode {
            PacerMode::Off => 0.0,
            PacerMode::Target(wpm) => wpm as f64,
            PacerMode::PersonalBest => {
                let pb = history.best_wpm();
                if pb > 0.0 {
                    pb
                } else {
                    60.0
                }
            }
        };
        let ghost_pacer = GhostPacer::new(pacer_mode, target_wpm);

        // Only ask once: if `track_progress` was already answered on a
        // previous launch, skip straight past the consent screen.
        let mode = if settings.track_progress.is_none() {
            Mode::Consent
        } else {
            Mode::Setup
        };

        let theme_id = settings.theme_id.unwrap_or_default();
        let practice_domain = settings.practice_domain.unwrap_or_default();
        let rust_topic = settings.rust_topic.unwrap_or_default();

        App {
            engine,
            latency_engine: LatencyEngine::new(),
            adaptive_bigrams: Vec::new(),
            history,
            history_path,
            settings_path,
            pending_sessions: VecDeque::new(),
            history_warning: None,
            history_error: None,
            settings_error: None,
            mode,
            should_quit: false,
            level: settings.level,
            training_mode: settings.training_mode,
            round_length: settings.round_length,
            layout,
            thumb_preference,
            ghost_pacer,
            practice_domain,
            rust_topic,
            setup_focus: SetupField::Domain,
            track_progress: settings.track_progress,
            target: Vec::new(),
            typed: Vec::new(),
            session_start: Instant::now(),
            initial_target_len: 0,
            dashboard_tab: DashboardTab::Trends,
            time_filter: TimeFilter::All,
            level_filter: LevelFilter::All,
            mode_filter: ModeFilter::All,
            layout_filter: None,
            heatmap_mode: HeatmapMode::FingerAccuracy,
            selected_heatmap_key: 'e',
            history_page_size: 10,
            history_table_state: {
                let mut state = TableState::default();
                state.select(Some(0));
                state
            },
            status_message: None,
            theme_id,
            keyboard_state: crate::ui::keyboard_live::LiveKeyboardState::new(),
            last_tick_at: Instant::now(),
            last_round_summary: None,
        }
    }

    pub fn cycle_theme(&mut self) {
        self.theme_id = self.theme_id.next();
        self.save_settings();
        self.status_message = Some(format!("Theme: {}", self.theme_id.label()));
    }

    pub fn theme(&self) -> Theme {
        theme::get_theme(self.theme_id)
    }

    // ---- Settings persistence ---------------------------------------

    fn save_settings(&mut self) {
        let settings = AppSettings {
            level: self.level,
            training_mode: self.training_mode,
            round_length: self.round_length,
            track_progress: self.track_progress,
            theme_id: Some(self.theme_id),
            thumb_preference: Some(self.thumb_preference),
            layout: Some(self.layout),
            pacer_mode: Some(self.ghost_pacer.mode),
            practice_domain: Some(self.practice_domain),
            rust_topic: Some(self.rust_topic),
        };
        if let Some(path) = &self.settings_path {
            self.settings_error = persistence::save_settings(path, &settings)
                .err()
                .map(|error| format!("Settings save failed: {error}"));
        }
    }

    pub fn set_layout(&mut self, layout: KeyboardLayout) {
        self.layout = layout;
        self.engine.set_layout(layout);
        self.selected_heatmap_key = heatmap_rows(layout)[1][0];
    }

    pub fn set_thumb_preference(&mut self, pref: ThumbPreference) {
        self.thumb_preference = pref;
        self.engine.set_thumb_preference(pref);
    }

    pub fn resolve_pacer_wpm(&self, mode: PacerMode) -> f64 {
        match mode {
            PacerMode::Off => 0.0,
            PacerMode::Target(wpm) => wpm as f64,
            PacerMode::PersonalBest => {
                let pb = self.history.best_wpm();
                if pb > 0.0 {
                    pb
                } else {
                    60.0
                }
            }
        }
    }

    pub fn set_pacer_mode(&mut self, mode: PacerMode) {
        let target_wpm = self.resolve_pacer_wpm(mode);
        self.ghost_pacer = GhostPacer::new(mode, target_wpm);
    }

    /// Answers the one-time "save my progress?" prompt and moves on to
    /// Setup. Called from `Mode::Consent`.
    pub fn set_tracking_consent(&mut self, enabled: bool) {
        self.track_progress = Some(enabled);
        self.save_settings();
        self.mode = Mode::Setup;
        self.status_message = Some(if enabled {
            "Progress tracking on — sessions will be saved locally.".to_string()
        } else {
            "Progress tracking off — new sessions remain in memory. Press [p] in Setup to change."
                .to_string()
        });
    }

    // ---- Setup screen ----------------------------------------------

    pub fn setup_toggle_focus(&mut self) {
        self.setup_focus = self.setup_focus.next();
    }

    pub fn setup_focus_next(&mut self) {
        self.setup_toggle_focus();
    }

    pub fn setup_focus_prev(&mut self) {
        self.setup_focus = self.setup_focus.prev();
    }

    pub fn setup_cycle_left(&mut self) {
        match self.setup_focus {
            SetupField::Domain => self.practice_domain = self.practice_domain.prev(),
            SetupField::TopicOrTraining => match self.practice_domain {
                PracticeDomain::NaturalLanguage => self.training_mode = self.training_mode.prev(),
                PracticeDomain::RustCode => self.rust_topic = self.rust_topic.prev(),
            },
            SetupField::Level => self.level = self.level.prev(),
            SetupField::Length => self.round_length = self.round_length.prev(),
            SetupField::Layout => self.set_layout(self.layout.prev()),
            SetupField::Thumb => self.set_thumb_preference(self.thumb_preference.prev()),
            SetupField::Pacer => self.set_pacer_mode(self.ghost_pacer.mode.prev()),
        }
        // Persist immediately (not just at round-start) so a value chosen
        // and then abandoned via Esc is still remembered next launch.
        self.save_settings();
    }

    pub fn setup_cycle_right(&mut self) {
        match self.setup_focus {
            SetupField::Domain => self.practice_domain = self.practice_domain.next(),
            SetupField::TopicOrTraining => match self.practice_domain {
                PracticeDomain::NaturalLanguage => self.training_mode = self.training_mode.next(),
                PracticeDomain::RustCode => self.rust_topic = self.rust_topic.next(),
            },
            SetupField::Level => self.level = self.level.next(),
            SetupField::Length => self.round_length = self.round_length.next(),
            SetupField::Layout => self.set_layout(self.layout.next()),
            SetupField::Thumb => self.set_thumb_preference(self.thumb_preference.next()),
            SetupField::Pacer => self.set_pacer_mode(self.ghost_pacer.mode.next()),
        }
        self.save_settings();
    }

    // ---- Typing round -----------------------------------------------

    /// Builds fresh practice text from current settings
    /// and enters `Mode::Typing`. Called from the Setup screen (Enter) and
    /// from the Dashboard's "practice again with same settings" flow.
    /// Rebuild adaptive statistics from completed rounds on the active layout.
    fn training_data(&self) -> (TypingEngine, RankedBigrams) {
        let mut engine = TypingEngine::new_with_options(self.layout, self.thumb_preference);
        let mut bigrams: HashMap<(char, char), BigramStat> = HashMap::new();
        let mut legacy: HashMap<Finger, (f64, usize)> = HashMap::new();
        for session in &self.history.sessions {
            if session.layout.is_some() && !session.matches_layout(self.layout) {
                continue;
            }
            for finger in Finger::ALL {
                let stats = engine.stats.entry(finger).or_default();
                let key = finger.as_key();
                stats.total_keystrokes += session.finger_keystrokes.get(key).copied().unwrap_or(0);
                stats.total_errors += session.finger_errors.get(key).copied().unwrap_or(0);
                if session.finger_keystrokes.is_empty() {
                    if let Some(&accuracy) = session
                        .finger_accuracy
                        .get(key)
                        .filter(|accuracy| (0.0..=100.0).contains(*accuracy))
                    {
                        let (sum, count) = legacy.entry(finger).or_default();
                        *sum += accuracy;
                        *count += 1;
                    }
                }
            }
            for record in &session.bigrams {
                let stat = bigrams.entry((record.first, record.second)).or_default();
                stat.total_occurrences += record.stat.total_occurrences;
                stat.total_latency_ms += record.stat.total_latency_ms;
                stat.error_count += record.stat.error_count;
            }
        }
        engine.legacy_accuracy = legacy
            .into_iter()
            .map(|(finger, (sum, count))| (finger, sum / count as f64))
            .collect();
        bigrams.retain(|(first, second), _| {
            first.is_ascii_alphanumeric() && second.is_ascii_alphanumeric()
        });
        (engine, rank_bigrams(&bigrams, 5))
    }

    pub fn start_new_round(&mut self) {
        let (training, slowest) = self.training_data();
        self.target = build_target_text(
            &training,
            &slowest,
            self.practice_domain,
            self.rust_topic,
            self.level,
            self.training_mode,
            self.round_length,
        );
        self.engine = training;
        self.adaptive_bigrams = slowest;
        self.initial_target_len = self.target.len();
        self.ghost_pacer.target_wpm = self.resolve_pacer_wpm(self.ghost_pacer.mode);
        self.reset_round();
    }

    fn reset_round(&mut self) {
        let now = Instant::now();
        self.typed.clear();
        self.latency_engine.reset(now);
        self.keyboard_state.reset_heat();
        self.session_start = now;
        self.last_tick_at = now;
        self.mode = Mode::Typing;
        self.status_message = None;
        self.auto_advance_leading_indent();
    }

    pub fn correct_characters(&self) -> usize {
        self.typed
            .iter()
            .filter(|typed| !typed.automatic && typed.is_correct())
            .count()
    }

    pub fn current_wpm(&self) -> f64 {
        round::wpm(
            self.correct_characters(),
            self.session_start.elapsed().as_secs_f64(),
        )
    }

    pub fn ghost_position(&self) -> (usize, usize) {
        let goal = self.ghost_pacer.ghost_char_index(
            self.session_start.elapsed().as_secs_f64(),
            self.target.len(),
        );
        let mut counted = 0;
        let mut leading = true;
        for (index, &ch) in self.target.iter().enumerate() {
            if ch == '\n' {
                leading = true;
                continue;
            }
            if leading && ch == ' ' && self.practice_domain == PracticeDomain::RustCode {
                continue;
            }
            leading = false;
            if counted == goal {
                return (index, counted);
            }
            counted += 1;
        }
        (self.target.len(), counted)
    }

    pub fn attempt_errors(&self) -> usize {
        self.latency_engine.errors
    }

    fn deadline_reached(&mut self, now: Instant) -> bool {
        if self.mode != Mode::Typing {
            return true;
        }
        if self
            .round_length
            .timed_duration_secs()
            .is_some_and(|limit| {
                now.saturating_duration_since(self.session_start)
                    .as_secs_f64()
                    >= limit
            })
        {
            self.finish_session(now);
            return true;
        }
        false
    }

    /// Automatically advances past leading indentation spaces on a new line for code drills.
    fn auto_advance_leading_indent(&mut self) {
        if self.practice_domain != PracticeDomain::RustCode {
            return;
        }
        while let Some(&' ') = self.target.get(self.typed.len()) {
            self.typed.push(TypedChar {
                expected: ' ',
                actual: ' ',
                at: Instant::now(),
                automatic: true,
            });
        }
    }

    /// Handles one printable character typed by the user during a typing
    /// round. Returns `true` if this keystroke completed the round.
    pub fn handle_char_input(&mut self, actual: char) -> bool {
        let now = Instant::now();
        if self.deadline_reached(now) {
            return true;
        }
        // Auto-advance past newline markers in code drills if user types the next character directly.
        // If user explicitly pressed Enter (actual == '\n'), we do not skip so it matches the expected '\n'.
        while let Some(&'\n') = self.target.get(self.typed.len()) {
            if actual == '\n' {
                break;
            }
            self.typed.push(TypedChar {
                expected: '\n',
                actual: '\n',
                at: Instant::now(),
                automatic: true,
            });
            self.auto_advance_leading_indent();
        }

        let idx = self.typed.len();
        let Some(expected) = self.target.get(idx).copied() else {
            self.finish_session(now);
            return true;
        };

        if actual != expected {
            self.keyboard_state.record_error(expected);
        }

        let prev_char = if idx > 0 {
            self.target.get(idx - 1).copied()
        } else {
            None
        };
        let finger = self.engine.finger_for_context(expected, prev_char);
        self.latency_engine
            .record_keystroke(expected, actual, finger, now);
        self.typed.push(TypedChar {
            expected,
            actual,
            at: now,
            automatic: false,
        });

        // If user typed Enter for a newline, auto-advance past any leading indentation on the new line
        if expected == '\n' && actual == '\n' {
            self.auto_advance_leading_indent();
        }

        if self.round_length.is_timed_sprint() {
            // Streaming replenishment: append words as user nears the end
            if self.target.len().saturating_sub(self.typed.len()) < 20 {
                let more = build_target_text(
                    &self.engine,
                    &self.adaptive_bigrams,
                    self.practice_domain,
                    self.rust_topic,
                    self.level,
                    self.training_mode,
                    RoundLength::Words15,
                );
                let sep = match self.practice_domain {
                    PracticeDomain::RustCode => '\n',
                    PracticeDomain::NaturalLanguage => ' ',
                };
                if !self.target.is_empty() && self.target.last() != Some(&sep) {
                    self.target.push(sep);
                }
                self.target.extend(more);
            }
            false
        } else if self.typed.len() >= self.target.len() {
            self.finish_session(now);
            true
        } else {
            false
        }
    }

    /// Removes the last committed character, letting the user correct a
    /// mistake mid-round. This does not retroactively "unrecord" the
    /// keystroke from engine statistics - the mistake genuinely happened
    /// and stays in the analytics; only the visible buffer rewinds.
    pub fn handle_backspace(&mut self) {
        if self.typed.is_empty() {
            return;
        }

        self.latency_engine.break_transition();
        // Smart Back-Skip for code drills:
        // If cursor is at the start of an indented line (preceded only by leading spaces and a newline),
        // pop all leading spaces and the newline in one go so cursor returns to end of previous line.
        if self.practice_domain == PracticeDomain::RustCode {
            if let Some(last) = self.typed.last() {
                if last.expected == ' ' && last.automatic {
                    let mut idx = self.typed.len() - 1;
                    while idx > 0 && self.typed[idx].automatic && self.typed[idx].expected == ' ' {
                        idx -= 1;
                    }
                    if self.typed[idx].expected == '\n' {
                        // Pop all leading spaces after the newline:
                        while self.typed.len() > idx + 1 {
                            self.typed.pop();
                        }
                        // Now pop the newline itself
                        self.typed.pop();
                        return;
                    }
                }
            }
        }

        self.typed.pop();
    }

    /// Deletes the current or previous word up to whitespace, matching
    /// standard terminal / editor Ctrl+W / Ctrl+Backspace behavior.
    pub fn handle_delete_word(&mut self) {
        if self.typed.is_empty() {
            return;
        }

        self.latency_engine.break_transition();
        // Step 1: Strip trailing spaces/newlines if user is on whitespace boundary
        while let Some(last) = self.typed.last() {
            if last.actual == ' ' || last.actual == '\n' {
                self.typed.pop();
            } else {
                break;
            }
        }

        // Step 2: Strip word characters up to previous whitespace or newline
        while let Some(last) = self.typed.last() {
            if last.actual != ' ' && last.actual != '\n' {
                self.typed.pop();
            } else {
                break;
            }
        }
    }

    /// Instantly restarts the current round from the beginning with the
    /// exact same target text (e.g. on Ctrl+R).
    pub fn restart_current_round(&mut self) {
        // Keep the original prompt on sprint retries; discard streamed extensions.
        if self.initial_target_len > 0 {
            self.target.truncate(self.initial_target_len);
        }
        self.reset_round();
        self.status_message = Some("Round restarted.".into());
    }

    pub fn cancel_round(&mut self) {
        self.typed.clear();
        self.target.clear();
        self.latency_engine.reset(Instant::now());
        self.mode = Mode::Setup;
        self.status_message = Some("Round canceled.".into());
    }

    pub fn tick(&mut self) {
        if self.mode != Mode::Typing {
            return;
        }
        let now = Instant::now();
        self.keyboard_state
            .decay(now.duration_since(self.last_tick_at).as_secs_f64());
        self.last_tick_at = now;
        self.deadline_reached(now);
    }

    pub fn save_pending(&mut self) {
        while let Some(session) = self.pending_sessions.front() {
            if let Err(error) = persistence::append_session(&self.history_path, session) {
                self.history_error = Some(format!(
                    "{} round(s) unsaved: {error}. [s] Retry save",
                    self.pending_sessions.len()
                ));
                return;
            }
            self.pending_sessions.pop_front();
        }
        self.history_error = None;
    }

    fn finish_session(&mut self, now: Instant) {
        if self.mode != Mode::Typing {
            return;
        }
        let elapsed = now
            .saturating_duration_since(self.session_start)
            .as_secs_f64();
        let duration = self
            .round_length
            .timed_duration_secs()
            .map_or(elapsed, |limit| elapsed.min(limit));
        let (summary, snapshot) = round::measure(self, duration);
        self.status_message = Some(if summary.total_keystrokes == 0 {
            "No input recorded. Start another round when ready.".into()
        } else if self.track_progress == Some(true) {
            self.pending_sessions.push_back(snapshot.clone());
            self.save_pending();
            if self.history_error.is_some() {
                "Round retained in memory.".into()
            } else {
                "Round saved locally.".into()
            }
        } else {
            "Round kept in memory (tracking off).".into()
        });
        if summary.total_keystrokes > 0 {
            self.history.push(snapshot);
        }
        if let PacerMode::Target(target) = self.ghost_pacer.mode {
            if summary.accuracy_pct.is_some_and(|acc| acc >= 96.0)
                && summary.net_wpm >= target as f64
            {
                let next = target.saturating_add(5);
                self.ghost_pacer = GhostPacer::new(PacerMode::Target(next), next as f64);
                self.save_settings();
                self.status_message = Some(format!("Target raised to {next} WPM!"));
            }
        }
        self.last_round_summary = Some(summary);
        // The debrief retains bounded chart samples and aggregates. Release
        // per-attempt storage as soon as the round is scored.
        self.latency_engine.reset(now);
        self.mode = Mode::Debrief;
    }

    // ---- Dashboard ----------------------------------------------------

    pub fn cycle_dashboard_tab(&mut self) {
        self.dashboard_tab = self.dashboard_tab.next();
    }

    pub fn prev_dashboard_tab(&mut self) {
        self.dashboard_tab = self.dashboard_tab.prev();
    }

    pub fn set_dashboard_tab(&mut self, tab: DashboardTab) {
        self.dashboard_tab = tab;
    }

    pub fn cycle_time_filter(&mut self) {
        self.time_filter = self.time_filter.next();
        self.history_first();
    }

    pub fn cycle_level_filter(&mut self) {
        self.level_filter = self.level_filter.next();
        self.history_first();
    }

    pub fn cycle_mode_filter(&mut self) {
        self.mode_filter = self.mode_filter.next();
        self.history_first();
    }

    pub fn cycle_heatmap_mode(&mut self) {
        self.heatmap_mode = self.heatmap_mode.next();
    }

    pub fn heatmap_layout(&self) -> KeyboardLayout {
        self.layout_filter.unwrap_or(self.layout)
    }

    pub fn cycle_layout_filter(&mut self) {
        self.layout_filter = match self.layout_filter {
            None => Some(KeyboardLayout::Qwerty),
            Some(KeyboardLayout::Dvorak) => None,
            Some(layout) => Some(layout.next()),
        };
        self.selected_heatmap_key = heatmap_rows(self.heatmap_layout())[1][0];
        self.history_first();
    }

    pub fn move_heatmap_selection(&mut self, row_delta: i32, col_delta: i32) {
        let rows = heatmap_rows(self.heatmap_layout());
        let (row, col) = rows
            .iter()
            .enumerate()
            .find_map(|(row, keys)| {
                keys.iter()
                    .position(|&key| key == self.selected_heatmap_key)
                    .map(|col| (row, col))
            })
            .unwrap_or((1, 0));
        let next_row = (row as i32 + row_delta).rem_euclid(rows.len() as i32) as usize;
        let row_len = rows[next_row].len();
        let next_col = if row_delta != 0 {
            col.min(row_len - 1)
        } else {
            (col as i32 + col_delta).rem_euclid(row_len as i32) as usize
        };
        self.selected_heatmap_key = rows[next_row][next_col];
    }

    pub fn history_next(&mut self, max: usize) {
        if max == 0 {
            self.history_table_state.select(None);
            return;
        }
        let next = match self.history_table_state.selected() {
            Some(i) if i + 1 < max => i + 1,
            _ => 0,
        };
        self.history_table_state.select(Some(next));
    }

    pub fn history_prev(&mut self, max: usize) {
        if max == 0 {
            self.history_table_state.select(None);
            return;
        }
        let prev = match self.history_table_state.selected() {
            Some(i) => {
                if i > 0 {
                    i - 1
                } else {
                    max.saturating_sub(1)
                }
            }
            None => 0,
        };
        self.history_table_state.select(Some(prev));
    }

    pub fn history_page_down(&mut self, max: usize, page: usize) {
        if max == 0 {
            return;
        }
        let next = match self.history_table_state.selected() {
            Some(i) => (i + page).min(max.saturating_sub(1)),
            None => 0,
        };
        self.history_table_state.select(Some(next));
    }

    pub fn history_page_up(&mut self, page: usize) {
        let prev = match self.history_table_state.selected() {
            Some(i) => i.saturating_sub(page),
            None => 0,
        };
        self.history_table_state.select(Some(prev));
    }

    pub fn history_first(&mut self) {
        self.history_table_state.select(Some(0));
    }

    pub fn history_last(&mut self, max: usize) {
        if max > 0 {
            self.history_table_state.select(Some(max - 1));
        }
    }

    pub fn filtered_sessions(&self) -> Vec<&SessionSnapshot> {
        let now = persistence::current_unix_timestamp();
        self.history
            .sessions
            .iter()
            .filter(|s| match self.time_filter {
                TimeFilter::All => true,
                TimeFilter::Last7Days => s.timestamp >= now.saturating_sub(7 * 86400),
                TimeFilter::Last30Days => s.timestamp >= now.saturating_sub(30 * 86400),
            })
            .filter(|s| match self.level_filter {
                LevelFilter::All => true,
                LevelFilter::Beginner => s.level.as_deref() == Some("Beginner"),
                LevelFilter::Intermediate => s.level.as_deref() == Some("Intermediate"),
                LevelFilter::Advanced => s.level.as_deref() == Some("Advanced"),
            })
            .filter(|s| {
                self.layout_filter
                    .is_none_or(|layout| s.matches_layout(layout))
            })
            .filter(|s| match self.mode_filter {
                ModeFilter::All => true,
                ModeFilter::Targeted => s.training_mode.as_deref() == Some("Targeted"),
                ModeFilter::Random => s.training_mode.as_deref() == Some("Random"),
                ModeFilter::BigramLadder => s.training_mode.as_deref() == Some("Bigram Ladder"),
                ModeFilter::CodeSyntax => s.training_mode.as_deref() == Some("Code Syntax"),
                ModeFilter::RustCode => s
                    .training_mode
                    .as_deref()
                    .is_some_and(|m| m.starts_with("Rust:")),
            })
            .collect()
    }

    pub fn filtered_summary(&self) -> FilteredSummary {
        let filtered = self.filtered_sessions();
        let total_count = self.history.sessions.len();
        let count = filtered.len();
        if count == 0 {
            return FilteredSummary {
                count: 0,
                total_count,
                legacy_count: 0,
                avg_wpm: 0.0,
                peak_wpm: 0.0,
                avg_accuracy: None,
                total_keystrokes: 0,
                total_errors: 0,
                streak_90: 0,
            };
        }
        let sum_wpm: f64 = filtered.iter().map(|s| s.wpm).sum();
        let peak_wpm = filtered.iter().map(|s| s.wpm).fold(0.0_f64, f64::max);
        let (sum_acc, accuracy_count) = filtered
            .iter()
            .filter_map(|s| s.accuracy())
            .fold((0.0, 0), |(sum, n), acc| (sum + acc, n + 1));
        let total_keystrokes: u64 = filtered
            .iter()
            .map(|s| s.total_keystrokes.unwrap_or(0))
            .sum();
        let total_errors: u64 = filtered.iter().map(|s| s.error_count.unwrap_or(0)).sum();

        let mut streak_90 = 0;
        for s in filtered.iter().rev() {
            if s.accuracy().is_some_and(|acc| acc >= 90.0) {
                streak_90 += 1;
            } else {
                break;
            }
        }

        FilteredSummary {
            count,
            total_count,
            legacy_count: filtered
                .iter()
                .filter(|session| session.id.is_none())
                .count(),
            avg_wpm: sum_wpm / count as f64,
            peak_wpm,
            avg_accuracy: (accuracy_count > 0).then(|| sum_acc / accuracy_count as f64),
            total_keystrokes,
            total_errors,
            streak_90,
        }
    }
}

/// Builds the practice text for a round from the current difficulty level
/// and training mode.
///
/// - `Beginner` always uses the short, weak-finger-biased word generator
///   from `generator.rs` (works fine with zero history, since it falls
///   back to a random sample when no finger has been used yet).
/// - `Intermediate`/`Advanced` pull from the finger-tagged paragraph bank
///   in `paragraphs.rs`, shaped to length/complexity by level.
/// - In `TrainingMode::Random`, the weakest-finger lookup is skipped
///   entirely so word/paragraph choice doesn't favor any particular
///   finger.
/// - `round_length` controls how much text is produced (word count),
///   independently of `level`: `level` only shapes *how* the text looks
///   (Beginner strips punctuation and lowercases; Intermediate/Advanced
///   keep the paragraph bank's natural casing and punctuation).
fn build_target_text(
    engine: &TypingEngine,
    slowest_bigrams: &[((char, char), f64)],
    domain: PracticeDomain,
    rust_topic: RustTopic,
    level: Level,
    mode: TrainingMode,
    round_length: RoundLength,
) -> Vec<char> {
    match domain {
        PracticeDomain::RustCode => {
            crate::drills::rust_drills::generate_rust_drill(rust_topic, level, round_length)
        }
        PracticeDomain::NaturalLanguage => match mode {
            TrainingMode::BigramLadder => {
                crate::drills::bigrams::generate_bigram_drill(slowest_bigrams, level, round_length)
            }
            TrainingMode::CodeMode => crate::drills::code::generate_code_drill(level, round_length),
            TrainingMode::FocusWeakest => {
                let target_finger = engine.get_most_faulty_finger().map(|(f, _)| f);
                let word_count = round_length.word_count();
                match level {
                    Level::Beginner => {
                        let text =
                            generator::generate_for_finger(engine, target_finger, word_count);
                        text.chars().collect()
                    }
                    Level::Intermediate | Level::Advanced => match target_finger {
                        Some(f) => paragraphs::pick_for_layout(f, engine, level, word_count),
                        None => paragraphs::pick_random(level, word_count),
                    },
                }
            }
            TrainingMode::Random => {
                let word_count = round_length.word_count();
                match level {
                    Level::Beginner => {
                        let text = generator::generate_for_finger(engine, None, word_count);
                        text.chars().collect()
                    }
                    Level::Intermediate | Level::Advanced => {
                        paragraphs::pick_random(level, word_count)
                    }
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_handle_delete_word() {
        let mut app = App::new_test();
        let chars = "hello world ";
        for c in chars.chars() {
            app.typed.push(TypedChar {
                expected: c,
                actual: c,
                at: Instant::now(),
                automatic: false,
            });
        }
        assert_eq!(app.typed.len(), 12);
        // First delete word should strip trailing space and "world"
        app.handle_delete_word();
        let remaining: String = app.typed.iter().map(|t| t.actual).collect();
        assert_eq!(remaining, "hello ");

        // Second delete word should strip trailing space and "hello"
        app.handle_delete_word();
        assert!(app.typed.is_empty());
    }

    #[test]
    fn test_restart_current_round() {
        let mut app = App::new_test();
        app.target = vec!['a', 'b', 'c'];
        app.typed.push(TypedChar {
            expected: 'a',
            actual: 'a',
            at: Instant::now(),
            automatic: false,
        });

        app.restart_current_round();
        assert!(app.typed.is_empty());
        assert_eq!(app.target, vec!['a', 'b', 'c']);
        assert_eq!(app.status_message.as_deref(), Some("Round restarted."));
    }

    #[test]
    fn test_round_length_cycling_and_timed_sprint() {
        assert_eq!(RoundLength::Sprint15.timed_duration_secs(), Some(15.0));
        assert_eq!(RoundLength::Sprint30.timed_duration_secs(), Some(30.0));
        assert_eq!(RoundLength::Sprint60.timed_duration_secs(), Some(60.0));
        assert_eq!(RoundLength::Words15.timed_duration_secs(), None);
        assert!(RoundLength::Sprint15.is_timed_sprint());
        assert!(!RoundLength::Words15.is_timed_sprint());

        // Test word counts across the ladder
        assert_eq!(RoundLength::Burst5.word_count(), 5);
        assert_eq!(RoundLength::Words10.word_count(), 10);
        assert_eq!(RoundLength::Words15.word_count(), 15);
        assert_eq!(RoundLength::Words20.word_count(), 20);
        assert_eq!(RoundLength::Words30.word_count(), 30);
        assert_eq!(RoundLength::Words40.word_count(), 40);
        assert_eq!(RoundLength::Words50.word_count(), 50);
        assert_eq!(RoundLength::Words60.word_count(), 60);

        // Test cycling wraps cleanly
        let mut rl = RoundLength::Sprint60;
        rl = rl.next();
        assert_eq!(rl, RoundLength::Burst5);
        rl = rl.prev();
        assert_eq!(rl, RoundLength::Sprint60);

        // Test serde backward-compatibility for legacy "Short", "Medium", "Long"
        let legacy_short: RoundLength = serde_json::from_str("\"Short\"").unwrap();
        assert_eq!(legacy_short, RoundLength::Words15);
        let legacy_med: RoundLength = serde_json::from_str("\"Medium\"").unwrap();
        assert_eq!(legacy_med, RoundLength::Words30);
        let legacy_long: RoundLength = serde_json::from_str("\"Long\"").unwrap();
        assert_eq!(legacy_long, RoundLength::Words50);
    }

    #[test]
    fn test_timed_sprint_streaming_replenishment() {
        let mut app = App::new_test();
        app.round_length = RoundLength::Sprint15;
        app.start_new_round();
        app.target = "short initial line".chars().collect();
        let initial_len = app.target.len();

        // Type almost to the end
        for &c in &app.target.clone() {
            app.handle_char_input(c);
        }

        // Target should have replenished with new words automatically
        assert!(app.target.len() > initial_len);
    }

    #[test]
    fn test_debrief_summary_generation() {
        let mut app = App::new_test();
        app.round_length = RoundLength::Words10;
        app.target = vec!['c', 'a', 't'];
        app.start_new_round();
        app.target = vec!['c', 'a', 't'];

        app.handle_char_input('c');
        app.handle_char_input('x'); // mistake ('a' -> 'x')
        app.handle_char_input('t');

        assert_eq!(app.mode, Mode::Debrief);
        let summary = app
            .last_round_summary
            .as_ref()
            .expect("summary should be populated");
        assert_eq!(summary.total_keystrokes, 3);
        assert_eq!(summary.errors, 1);
        assert!(!summary.velocity_timeline.is_empty());
        assert_eq!(summary.error_points.len(), 1);
    }

    #[test]
    fn test_dashboard_tab_and_filter_cycling() {
        let mut app = App::new_test();
        assert_eq!(app.dashboard_tab, DashboardTab::Trends);
        app.cycle_dashboard_tab();
        assert_eq!(app.dashboard_tab, DashboardTab::KeyboardHeatmap);
        app.cycle_dashboard_tab();
        assert_eq!(app.dashboard_tab, DashboardTab::FingerLoad);
        app.cycle_dashboard_tab();
        assert_eq!(app.dashboard_tab, DashboardTab::LevelComparison);
        app.cycle_dashboard_tab();
        assert_eq!(app.dashboard_tab, DashboardTab::SessionHistory);
        app.cycle_dashboard_tab();
        assert_eq!(app.dashboard_tab, DashboardTab::Trends);
        app.prev_dashboard_tab();
        assert_eq!(app.dashboard_tab, DashboardTab::SessionHistory);

        // Filters cycling
        assert_eq!(app.time_filter, TimeFilter::All);
        app.cycle_time_filter();
        assert_eq!(app.time_filter, TimeFilter::Last7Days);
        app.cycle_time_filter();
        assert_eq!(app.time_filter, TimeFilter::Last30Days);
        app.cycle_time_filter();
        assert_eq!(app.time_filter, TimeFilter::All);

        assert_eq!(app.level_filter, LevelFilter::All);
        app.cycle_level_filter();
        assert_eq!(app.level_filter, LevelFilter::Beginner);

        assert_eq!(app.mode_filter, ModeFilter::All);
        app.cycle_mode_filter();
        assert_eq!(app.mode_filter, ModeFilter::Targeted);

        assert_eq!(app.heatmap_mode, HeatmapMode::FingerAccuracy);
        app.cycle_heatmap_mode();
        assert_eq!(app.heatmap_mode, HeatmapMode::KeyErrors);
    }

    #[test]
    fn test_filtered_sessions_and_summary() {
        let mut app = App::new_test();
        app.history.sessions.clear();
        let now = crate::persistence::current_unix_timestamp();

        let s1 = SessionSnapshot {
            timestamp: now,
            wpm: 60.0,
            finger_accuracy: std::collections::HashMap::new(),
            session_duration_secs: Some(30.0),
            level: Some("Beginner".to_string()),
            training_mode: Some("Random".to_string()),
            round_length: Some("Short".to_string()),
            overall_accuracy: Some(95.0),
            total_keystrokes: Some(150),
            correct_keystrokes: Some(142),
            error_count: Some(8),
            finger_keystrokes: std::collections::HashMap::new(),
            finger_errors: std::collections::HashMap::new(),
            top_mistakes: None,
            avg_iki_ms: Some(150.0),
            consistency_pct: Some(88.0),
            ..SessionSnapshot::default()
        };

        let s2 = SessionSnapshot {
            timestamp: now - 10 * 86400, // 10 days ago
            wpm: 80.0,
            finger_accuracy: std::collections::HashMap::new(),
            session_duration_secs: Some(45.0),
            level: Some("Advanced".to_string()),
            training_mode: Some("Targeted".to_string()),
            round_length: Some("Medium".to_string()),
            overall_accuracy: Some(98.0),
            total_keystrokes: Some(250),
            correct_keystrokes: Some(245),
            error_count: Some(5),
            finger_keystrokes: std::collections::HashMap::new(),
            finger_errors: std::collections::HashMap::new(),
            top_mistakes: None,
            avg_iki_ms: Some(130.0),
            consistency_pct: Some(94.0),
            ..SessionSnapshot::default()
        };

        app.history.push(s1);
        app.history.push(s2);

        // Filter: All
        let all_filtered = app.filtered_sessions();
        assert_eq!(all_filtered.len(), 2);
        let summary = app.filtered_summary();
        assert_eq!(summary.count, 2);
        assert_eq!(summary.peak_wpm, 80.0);
        assert_eq!(summary.total_keystrokes, 400);

        // Filter: Last 7 days
        app.time_filter = TimeFilter::Last7Days;
        let last_7 = app.filtered_sessions();
        assert_eq!(last_7.len(), 1);
        assert_eq!(last_7[0].level.as_deref(), Some("Beginner"));

        // Filter: Level Advanced
        app.time_filter = TimeFilter::All;
        app.level_filter = LevelFilter::Advanced;
        let adv_filtered = app.filtered_sessions();
        assert_eq!(adv_filtered.len(), 1);
        assert_eq!(adv_filtered[0].wpm, 80.0);
    }

    #[test]
    fn test_heatmap_and_history_navigation() {
        let mut app = App::new_test();
        app.selected_heatmap_key = 'e';

        // Move right from 'e' in row 1 -> 'r'
        app.move_heatmap_selection(0, 1);
        assert_eq!(app.selected_heatmap_key, 'r');

        // Move down from 'r' -> 'f'
        app.move_heatmap_selection(1, 0);
        assert_eq!(app.selected_heatmap_key, 'f');

        // History table navigation
        app.history_next(5);
        assert_eq!(app.history_table_state.selected(), Some(1));
        app.history_prev(5);
        assert_eq!(app.history_table_state.selected(), Some(0));
        app.history_last(5);
        assert_eq!(app.history_table_state.selected(), Some(4));
        app.history_first();
        assert_eq!(app.history_table_state.selected(), Some(0));
    }

    #[test]
    fn test_setup_field_navigation_and_domain_cycling() {
        let mut app = App::new_test();
        app.setup_focus = SetupField::Domain;

        // Verify focus navigation
        app.setup_focus_next();
        assert_eq!(app.setup_focus, SetupField::TopicOrTraining);
        app.setup_focus_next();
        assert_eq!(app.setup_focus, SetupField::Level);
        app.setup_focus_next();
        assert_eq!(app.setup_focus, SetupField::Length);
        app.setup_focus_next();
        assert_eq!(app.setup_focus, SetupField::Layout);
        app.setup_focus_next();
        assert_eq!(app.setup_focus, SetupField::Thumb);
        app.setup_focus_next();
        assert_eq!(app.setup_focus, SetupField::Pacer);
        app.setup_focus_next();
        assert_eq!(app.setup_focus, SetupField::Domain);

        app.setup_focus_prev();
        assert_eq!(app.setup_focus, SetupField::Pacer);

        // Verify domain cycling
        app.setup_focus = SetupField::Domain;
        app.practice_domain = PracticeDomain::NaturalLanguage;
        app.setup_cycle_right();
        assert_eq!(app.practice_domain, PracticeDomain::RustCode);
        app.setup_cycle_right();
        assert_eq!(app.practice_domain, PracticeDomain::NaturalLanguage);
        app.setup_cycle_left();
        assert_eq!(app.practice_domain, PracticeDomain::RustCode);

        // Verify topic cycling when domain is RustCode
        app.setup_focus = SetupField::TopicOrTraining;
        app.rust_topic = RustTopic::OwnershipLifetimes;
        app.setup_cycle_right();
        assert_eq!(app.rust_topic, RustTopic::SmartPointers);
        app.setup_cycle_left();
        assert_eq!(app.rust_topic, RustTopic::OwnershipLifetimes);
        app.setup_cycle_left();
        assert_eq!(app.rust_topic, RustTopic::All);

        // Verify training mode cycling when domain is NaturalLanguage
        app.practice_domain = PracticeDomain::NaturalLanguage;
        app.training_mode = TrainingMode::FocusWeakest;
        app.setup_cycle_right();
        assert_eq!(app.training_mode, TrainingMode::Random);
    }

    #[test]
    fn test_rust_drill_generation_in_app() {
        let app = App::new_test();
        let slowest: Vec<((char, char), f64)> = vec![];

        for topic in RustTopic::ALL {
            for level in [Level::Beginner, Level::Intermediate, Level::Advanced] {
                let target = build_target_text(
                    &app.engine,
                    &slowest,
                    PracticeDomain::RustCode,
                    topic,
                    level,
                    TrainingMode::FocusWeakest,
                    RoundLength::Words15,
                );
                assert!(
                    !target.is_empty(),
                    "Failed target generation for {:?} at {:?}",
                    topic,
                    level
                );
                let text: String = target.into_iter().collect();
                assert!(
                    text.contains(';')
                        || text.contains('{')
                        || text.contains('(')
                        || text.contains(':')
                        || text.contains('&')
                        || text.contains('='),
                    "Target for {:?} ({:?}) should contain code syntax: {}",
                    topic,
                    level,
                    text
                );
            }
        }
    }

    #[test]
    fn test_mode_filter_rust_code() {
        let mut app = App::new_test();
        app.history.sessions.clear();
        let now = crate::persistence::current_unix_timestamp();

        let rust_session = SessionSnapshot {
            timestamp: now,
            wpm: 55.0,
            finger_accuracy: std::collections::HashMap::new(),
            session_duration_secs: Some(30.0),
            level: Some("Intermediate".to_string()),
            training_mode: Some("Rust: Ownership & Lifetimes".to_string()),
            round_length: Some("15 words".to_string()),
            overall_accuracy: Some(96.0),
            total_keystrokes: Some(120),
            correct_keystrokes: Some(115),
            error_count: Some(5),
            finger_keystrokes: std::collections::HashMap::new(),
            finger_errors: std::collections::HashMap::new(),
            top_mistakes: None,
            avg_iki_ms: Some(140.0),
            consistency_pct: Some(90.0),
            ..SessionSnapshot::default()
        };

        let nl_session = SessionSnapshot {
            timestamp: now - 60,
            wpm: 65.0,
            finger_accuracy: std::collections::HashMap::new(),
            session_duration_secs: Some(30.0),
            level: Some("Intermediate".to_string()),
            training_mode: Some("Targeted".to_string()),
            round_length: Some("15 words".to_string()),
            overall_accuracy: Some(98.0),
            total_keystrokes: Some(140),
            correct_keystrokes: Some(137),
            error_count: Some(3),
            finger_keystrokes: std::collections::HashMap::new(),
            finger_errors: std::collections::HashMap::new(),
            top_mistakes: None,
            avg_iki_ms: Some(120.0),
            consistency_pct: Some(92.0),
            ..SessionSnapshot::default()
        };

        app.history.push(rust_session);
        app.history.push(nl_session);

        app.mode_filter = ModeFilter::RustCode;
        let filtered = app.filtered_sessions();
        assert_eq!(filtered.len(), 1);
        assert_eq!(
            filtered[0].training_mode.as_deref(),
            Some("Rust: Ownership & Lifetimes")
        );

        app.mode_filter = ModeFilter::Targeted;
        let filtered_targeted = app.filtered_sessions();
        assert_eq!(filtered_targeted.len(), 1);
        assert_eq!(
            filtered_targeted[0].training_mode.as_deref(),
            Some("Targeted")
        );
    }

    #[test]
    fn test_newline_auto_advance_and_explicit_enter() {
        let mut app = App::new_test();
        app.round_length = RoundLength::Words10;
        app.target = vec!['a', ';', '\n', 'b', ';'];
        app.start_new_round();
        app.target = vec!['a', ';', '\n', 'b', ';'];

        // Test 1: Typing 'a', then ';', then 'b' should auto-advance past '\n'
        app.handle_char_input('a');
        app.handle_char_input(';');
        // Cursor is now at '\n'. User directly types 'b' (no Enter key):
        app.handle_char_input('b');
        // 'typed' should contain 'a', ';', '\n' (auto-advanced), and 'b'
        assert_eq!(app.typed.len(), 4);
        assert_eq!(app.typed[2].expected, '\n');
        assert_eq!(app.typed[2].actual, '\n');
        assert_eq!(app.typed[3].expected, 'b');
        assert_eq!(app.typed[3].actual, 'b');

        // Test 2: Explicit Enter press
        let mut app2 = App::new_test();
        app2.round_length = RoundLength::Words10;
        app2.target = vec!['x', '\n', 'y'];
        app2.start_new_round();
        app2.target = vec!['x', '\n', 'y'];

        app2.handle_char_input('x');
        // Explicit Enter
        app2.handle_char_input('\n');
        assert_eq!(app2.typed.len(), 2);
        assert_eq!(app2.typed[1].expected, '\n');
        assert_eq!(app2.typed[1].actual, '\n');
        assert!(app2.typed[1].is_correct());
        app2.handle_char_input('y');
        assert_eq!(app2.typed.len(), 3);
        assert_eq!(app2.mode, Mode::Debrief);
    }

    #[test]
    fn test_handle_delete_word_across_newlines() {
        let mut app = App::new_test();
        let chars = "let a = 1;\nlet b = 2;";
        for c in chars.chars() {
            app.typed.push(TypedChar {
                expected: c,
                actual: c,
                at: Instant::now(),
                automatic: false,
            });
        }
        // First delete word should delete "2;"
        app.handle_delete_word();
        let remaining: String = app.typed.iter().map(|t| t.actual).collect();
        assert_eq!(remaining, "let a = 1;\nlet b = ");

        // Second delete word should delete "="
        app.handle_delete_word();
        let remaining: String = app.typed.iter().map(|t| t.actual).collect();
        assert_eq!(remaining, "let a = 1;\nlet b ");

        // Third delete word should delete "b"
        app.handle_delete_word();
        let remaining: String = app.typed.iter().map(|t| t.actual).collect();
        assert_eq!(remaining, "let a = 1;\nlet ");

        // Fourth delete word should delete "let" (leaving the newline of previous line)
        app.handle_delete_word();
        let remaining: String = app.typed.iter().map(|t| t.actual).collect();
        assert_eq!(remaining, "let a = 1;\n");

        // Fifth delete word strips the newline and "1;"
        app.handle_delete_word();
        let remaining: String = app.typed.iter().map(|t| t.actual).collect();
        assert_eq!(remaining, "let a = ");
    }

    #[test]
    fn test_rust_drill_contains_newlines_between_statements() {
        let app = App::new_test();
        let slowest: Vec<((char, char), f64)> = vec![];
        let target = build_target_text(
            &app.engine,
            &slowest,
            PracticeDomain::RustCode,
            RustTopic::OwnershipLifetimes,
            Level::Beginner,
            TrainingMode::FocusWeakest,
            RoundLength::Words20,
        );
        let text: String = target.into_iter().collect();
        assert!(
            text.contains('\n'),
            "Generated Rust drill must contain newlines between statements: {}",
            text
        );
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines.len() >= 2,
            "Expected multiple lines in Rust drill, got {}",
            lines.len()
        );
    }

    #[test]
    fn test_auto_advance_leading_indent_and_smart_backspace() {
        let mut app = App::new_test();
        app.practice_domain = PracticeDomain::RustCode;
        app.round_length = RoundLength::Words10;
        // Target: "{\n    x;\n}"
        app.target = vec!['{', '\n', ' ', ' ', ' ', ' ', 'x', ';', '\n', '}'];
        app.start_new_round();
        app.practice_domain = PracticeDomain::RustCode;
        app.target = vec!['{', '\n', ' ', ' ', ' ', ' ', 'x', ';', '\n', '}'];

        // Type '{'
        app.handle_char_input('{');
        assert_eq!(app.typed.len(), 1);

        // Type '\n' (Enter key)
        app.handle_char_input('\n');
        // Smart auto-indent should have automatically filled '\n' AND the 4 leading spaces!
        // So typed.len() should now be 1 ('{') + 1 ('\n') + 4 (' ') = 6!
        assert_eq!(app.typed.len(), 6);
        assert_eq!(app.typed[1].expected, '\n');
        assert_eq!(app.typed[2].expected, ' ');
        assert_eq!(app.typed[3].expected, ' ');
        assert_eq!(app.typed[4].expected, ' ');
        assert_eq!(app.typed[5].expected, ' ');

        // Smart Back-skip: Pressing Backspace from the start of the indented line
        // should pop all 4 leading spaces AND the newline in one press, landing back at '{'!
        app.handle_backspace();
        assert_eq!(app.typed.len(), 1);
        assert_eq!(app.typed[0].expected, '{');

        // Now test auto-advance when typing directly: type '\n' again
        app.handle_char_input('\n');
        assert_eq!(app.typed.len(), 6);

        // Type 'x'
        app.handle_char_input('x');
        assert_eq!(app.typed.len(), 7);
        assert_eq!(app.typed[6].expected, 'x');

        // Backspacing 'x' should pop only 'x'
        app.handle_backspace();
        assert_eq!(app.typed.len(), 6);

        // Another backspace should smart back-skip to '{'
        app.handle_backspace();
        assert_eq!(app.typed.len(), 1);
        assert_eq!(app.typed[0].expected, '{');
    }

    #[test]
    fn test_rust_drill_has_four_space_indentation() {
        let app = App::new_test();
        let slowest: Vec<((char, char), f64)> = vec![];
        let target = build_target_text(
            &app.engine,
            &slowest,
            PracticeDomain::RustCode,
            RustTopic::SmartPointers,
            Level::Intermediate,
            TrainingMode::FocusWeakest,
            RoundLength::Words30,
        );
        let text: String = target.into_iter().collect();
        assert!(
            text.contains("\n    "),
            "Rust code drills must contain 4-space indented blocks: {}",
            text
        );
    }
}

#[cfg(test)]
mod regression_tests {
    use super::*;
    use crate::{
        engine::latency::TransitionClass, persistence::test_support::TestDir,
        ui::keyboard_heatmap::aggregate_key_stats,
    };

    fn practice(text: &str, domain: PracticeDomain) -> App {
        let mut app = App::new_test();
        app.practice_domain = domain;
        app.round_length = RoundLength::Words10;
        app.start_new_round();
        app.target = text.chars().collect();
        app.initial_target_len = app.target.len();
        let start = Instant::now() - Duration::from_secs(10);
        app.session_start = start;
        app.latency_engine.reset(start);
        app
    }

    #[test]
    fn net_speed_and_corrected_attempts_are_consistent() {
        let mut app = practice("abcde", PracticeDomain::NaturalLanguage);
        for _ in 0..5 {
            app.handle_char_input('x');
        }
        let summary = app.last_round_summary.as_ref().unwrap();
        assert_eq!(summary.net_wpm, 0.0);
        assert!(summary.raw_wpm > 0.0);
        assert_eq!(summary.accuracy_pct, Some(0.0));
        let mut app = practice("ab", PracticeDomain::NaturalLanguage);
        app.handle_char_input('x');
        app.handle_backspace();
        app.handle_char_input('a');
        app.handle_char_input('b');
        let summary = app.last_round_summary.as_ref().unwrap();
        assert_eq!(summary.total_keystrokes, 3);
        assert_eq!(summary.errors, 1);
        assert!((summary.accuracy_pct.unwrap() - 200.0 / 3.0).abs() < 0.001);
        assert_eq!(summary.error_points.len(), 1);
        assert!(summary.raw_wpm > summary.net_wpm);
        assert_eq!(
            app.history.sessions[0].finger_errors[Finger::LeftPinky.as_key()],
            1
        );
        let aggregate = aggregate_key_stats(&app);
        assert_eq!((aggregate[&'a'].keystrokes, aggregate[&'a'].errors), (2, 1));
    }

    #[test]
    fn autofill_has_no_physical_strokes() {
        let mut app = practice("a\n    b", PracticeDomain::RustCode);
        app.handle_char_input('a');
        app.handle_char_input('b');
        let summary = app.last_round_summary.as_ref().unwrap();
        assert_eq!(app.typed.len(), 7);
        assert_eq!(summary.total_keystrokes, 2);
        assert_eq!(summary.net_wpm, summary.raw_wpm);
        assert_eq!(app.history.sessions[0].key_stats.len(), 2);
    }

    #[test]
    fn deadline_rejects_late_input_and_idle_sprint_is_unmeasured() {
        let mut app = practice("abc", PracticeDomain::NaturalLanguage);
        app.round_length = RoundLength::Sprint15;
        app.session_start = Instant::now() - Duration::from_secs(16);
        app.handle_char_input('a');
        let summary = app.last_round_summary.as_ref().unwrap();
        assert_eq!(summary.duration_secs, 15.0);
        assert_eq!(summary.total_keystrokes, 0);
        assert_eq!(summary.accuracy_pct, None);
        assert_eq!(summary.consistency_pct, None);
        assert!(app.history.sessions.is_empty());
        app.tick();
        assert!(app.history.sessions.is_empty());
    }

    #[test]
    fn successful_pacer_progression_survives_round_and_launch() {
        let dir = TestDir::new();
        let mut app = practice("abcde", PracticeDomain::NaturalLanguage);
        let start = Instant::now() - Duration::from_millis(500);
        app.session_start = start;
        app.latency_engine.reset(start);
        app.settings_path = Some(dir.join("settings.json"));
        app.set_pacer_mode(PacerMode::Target(40));
        for c in "abcde".chars() {
            app.handle_char_input(c);
        }
        assert_eq!(app.ghost_pacer.mode, PacerMode::Target(45));
        app.start_new_round();
        assert_eq!(app.ghost_pacer.target_wpm, 45.0);
        assert_eq!(
            persistence::load_settings(app.settings_path.as_ref().unwrap())
                .unwrap()
                .pacer_mode,
            Some(PacerMode::Target(45))
        );
    }

    #[test]
    fn saved_heatmap_and_adaptive_data_survive_reopening() {
        let dir = TestDir::new();
        let mut app = practice("athth;", PracticeDomain::NaturalLanguage);
        app.training_mode = TrainingMode::CodeMode;
        app.track_progress = Some(true);
        app.history_path = dir.join("history.json");
        for c in "xthth:".chars() {
            app.handle_char_input(c);
        }
        let stats = aggregate_key_stats(&app);
        assert_eq!(stats[&';'].substitutions[&':'], 1);
        assert_eq!(stats[&'t'].keystrokes, 2);
        assert_eq!(stats[&'a'].errors, 1);
        assert!(app.history.sessions[0]
            .transitions
            .contains_key(&TransitionClass::AlternatingHands));
        let mut reopened = App::new_test();
        reopened.history = persistence::load_history(&app.history_path).history;
        let stats = aggregate_key_stats(&reopened);
        assert_eq!(stats[&';'].substitutions[&':'], 1);
        assert_eq!(stats[&'t'].keystrokes, 2);
        let (engine, slowest) = reopened.training_data();
        assert!(engine.get_most_faulty_finger().is_some());
        assert!(slowest.iter().any(|(pair, _)| *pair == ('t', 'h')));
        reopened.mode_filter = ModeFilter::CodeSyntax;
        assert_eq!(reopened.filtered_sessions().len(), 1);
        reopened.mode_filter = ModeFilter::Targeted;
        assert!(aggregate_key_stats(&reopened).is_empty());
        reopened.mode_filter = ModeFilter::All;
        reopened.layout_filter = Some(KeyboardLayout::Dvorak);
        assert!(aggregate_key_stats(&reopened).is_empty());
    }

    #[test]
    fn failed_write_is_visible_and_retry_retains_round() {
        let dir = TestDir::new();
        let mut app = practice("abcde", PracticeDomain::NaturalLanguage);
        let blocked = dir.join("blocked");
        std::fs::write(&blocked, "file").unwrap();
        app.track_progress = Some(true);
        app.history_path = blocked.join("history.json");
        app.ghost_pacer = GhostPacer::new(PacerMode::Target(1), 1.0);
        for c in "abcde".chars() {
            app.handle_char_input(c);
        }
        assert!(app.history_error.is_some());
        assert_eq!(app.history.sessions.len(), 1);
        app.history_path = dir.join("recovered.json");
        app.save_pending();
        assert!(app.history_error.is_none());
        assert_eq!(
            persistence::load_history(&app.history_path)
                .history
                .sessions
                .len(),
            1
        );
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn accuracy_only_legacy_data_guides_targeting_without_fake_strokes() {
        let mut app = App::new_test();
        let snapshot = SessionSnapshot {
            finger_accuracy: [(Finger::LeftRing.as_key().to_string(), 72.0)]
                .into_iter()
                .collect(),
            ..SessionSnapshot::default()
        };
        app.history.push(snapshot);
        let (engine, _) = app.training_data();
        assert_eq!(engine.get_most_faulty_finger().unwrap().0, Finger::LeftRing);
        assert_eq!(engine.stats[&Finger::LeftRing].total_keystrokes, 0);
        assert_eq!(app.filtered_summary().legacy_count, 1);
        assert_eq!(app.filtered_summary().avg_accuracy, None);
    }
}
