//! Comparison across every training mode and difficulty, including old records.
use crate::{app::App, persistence::SessionSnapshot, theme::Theme};
use ratatui::{
    layout::{Constraint, Rect},
    style::{Modifier, Style},
    widgets::{Cell, Paragraph, Row, Table},
    Frame,
};

#[derive(Default)]
struct Category {
    rounds: usize,
    speed: f64,
    peak: f64,
    accuracy: f64,
    measured: usize,
    keys: u64,
    errors: u64,
}
impl Category {
    fn add(&mut self, s: &SessionSnapshot) {
        self.rounds += 1;
        self.speed += s.wpm;
        self.peak = self.peak.max(s.wpm);
        if let Some(acc) = s.accuracy() {
            self.accuracy += acc;
            self.measured += 1;
        }
        self.keys += s.total_keystrokes.unwrap_or(0);
        self.errors += s.error_count.unwrap_or(0);
    }
    fn row(&self, label: &str, theme: &Theme) -> Row<'static> {
        let acc = (self.measured > 0).then(|| self.accuracy / self.measured as f64);
        Row::new(vec![
            Cell::from(label.to_string()),
            Cell::from(self.rounds.to_string()),
            Cell::from(if self.rounds > 0 {
                format!("{:.1}", self.speed / self.rounds as f64)
            } else {
                "—".into()
            }),
            Cell::from(if self.rounds > 0 {
                format!("{:.1}", self.peak)
            } else {
                "—".into()
            }),
            Cell::from(super::percent(acc)).style(Style::default().fg(match acc {
                Some(a) if a >= 95.0 => theme.correct,
                Some(a) if a >= 90.0 => theme.warning,
                Some(_) => theme.error,
                None => theme.muted,
            })),
            Cell::from(self.keys.to_string()),
            Cell::from(self.errors.to_string()),
        ])
    }
}

pub fn draw_levels(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let filtered = app.filtered_sessions();
    if filtered.is_empty() {
        frame.render_widget(
            Paragraph::new("No sessions match these filters.")
                .block(theme.block("Performance breakdown")),
            area,
        );
        return;
    }
    let mut levels: [Category; 4] = std::array::from_fn(|_| Category::default());
    let mut modes: [Category; 6] = std::array::from_fn(|_| Category::default());
    for s in filtered {
        levels[match s.level.as_deref() {
            Some("Beginner") => 0,
            Some("Intermediate") => 1,
            Some("Advanced") => 2,
            _ => 3,
        }]
        .add(s);
        modes[match s.training_mode.as_deref() {
            Some("Targeted") => 0,
            Some("Random") => 1,
            Some("Bigram Ladder") => 2,
            Some("Code Syntax") => 3,
            Some(mode) if mode.starts_with("Rust:") => 4,
            _ => 5,
        }]
        .add(s);
    }
    let mut rows: Vec<_> = ["Beginner", "Intermediate", "Advanced", "Unknown level"]
        .iter()
        .zip(&levels)
        .filter(|(label, m)| **label != "Unknown level" || m.rounds > 0)
        .map(|(label, m)| m.row(label, theme))
        .collect();
    rows.extend(
        [
            "Targeted",
            "Random",
            "Bigram Ladder",
            "Code Syntax",
            "Rust Code",
            "Unknown mode",
        ]
        .iter()
        .zip(&modes)
        .filter(|(label, m)| **label != "Unknown mode" || m.rounds > 0)
        .map(|(label, m)| m.row(label, theme)),
    );
    let table = Table::new(
        rows,
        [
            Constraint::Min(14),
            Constraint::Length(7),
            Constraint::Length(7),
            Constraint::Length(7),
            Constraint::Length(8),
            Constraint::Length(7),
            Constraint::Length(6),
        ],
    )
    .header(
        Row::new([
            "Level / mode",
            "Rounds",
            "Avg WPM",
            "Peak",
            "Acc",
            "Keys",
            "Errors",
        ])
        .style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
    )
    .block(theme.block("Difficulty & training mode"));
    frame.render_widget(table, area);
}
