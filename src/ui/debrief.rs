//! Post-round debrief and instant replay screen.
//!
//! Provides immediate biomechanical feedback after a practice round:
//! - Scorecard (Speed, Raw Speed, Accuracy, Consistency, Duration)
//! - Braille velocity timeline with mistake scatter markers
//! - Slowest bigrams with anatomical finger guidance
//! - Mistake substitution matrix
//! - Muscle-memory retry shortcuts ('r', 'w', Enter, Tab, Esc)

use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    symbols,
    text::{Line, Span},
    widgets::{Axis, Chart, Dataset, GraphType, Paragraph},
    Frame,
};

use crate::app::App;
use crate::theme::Theme;

pub fn draw_debrief(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let Some(summary) = &app.last_round_summary else {
        let msg = Paragraph::new("No session summary available. Press [Enter] for Setup.")
            .alignment(Alignment::Center)
            .block(theme.block("Debrief"));
        frame.render_widget(msg, area);
        return;
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4), // Scorecard
            Constraint::Min(10),   // Velocity Timeline + Choke Points
            Constraint::Length(2), // Transition breakdown
        ])
        .split(area);

    let scorecard = Paragraph::new(vec![
        Line::styled(
            format!(
                "{:.1} WPM net  •  {:.1} WPM raw  •  Accuracy {}",
                summary.net_wpm,
                summary.raw_wpm,
                super::percent(summary.accuracy_pct)
            ),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Line::from(format!(
            "Keys {}  •  Errors {}  •  Rhythm {}  •  {:.1}s",
            summary.total_keystrokes,
            summary.errors,
            super::percent(summary.consistency_pct),
            summary.duration_secs
        )),
    ])
    .alignment(Alignment::Center)
    .block(theme.block_focused("Round results"));
    frame.render_widget(scorecard, rows[0]);

    // 2. Main Middle Area: Chart on Left (55%), Choke points on Right (45%)
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(rows[1]);

    // Left: Velocity Timeline Chart
    let max_t = summary.duration_secs.max(5.0);
    let peak_wpm = summary
        .velocity_timeline
        .iter()
        .map(|p| p.1)
        .fold(0.0f64, f64::max);
    let max_y = (peak_wpm * 1.15).max(80.0);

    let x_labels = vec![
        Span::raw("0s"),
        Span::raw(format!("{:.0}s", max_t / 2.0)),
        Span::raw(format!("{:.0}s", max_t)),
    ];
    let y_labels = vec![
        Span::raw("0"),
        Span::raw(format!("{:.0}", max_y / 2.0)),
        Span::raw(format!("{:.0}", max_y)),
    ];

    let datasets = vec![
        Dataset::default()
            .name("Velocity (WPM)")
            .marker(symbols::Marker::Braille)
            .graph_type(GraphType::Line)
            .style(Style::default().fg(theme.correct))
            .data(&summary.velocity_timeline),
        Dataset::default()
            .name("Mistakes (■)")
            .marker(symbols::Marker::Block)
            .graph_type(GraphType::Scatter)
            .style(Style::default().fg(theme.error))
            .data(&summary.error_points),
    ];

    let chart = Chart::new(datasets)
        .block(theme.block("Keystroke Velocity Curve & Error Plot"))
        .x_axis(
            Axis::default()
                .title("Time (s)")
                .style(Style::default().fg(theme.muted))
                .bounds([0.0, max_t])
                .labels(x_labels),
        )
        .y_axis(
            Axis::default()
                .title("WPM")
                .style(Style::default().fg(theme.muted))
                .bounds([0.0, max_y])
                .labels(y_labels),
        );
    frame.render_widget(chart, cols[0]);

    // Right: Slowest Bigrams & Mistake Substitutions
    let right_rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(cols[1]);

    // Slowest Bigrams
    let mut bigram_lines: Vec<Line> = Vec::new();
    if summary.slowest_bigrams.is_empty() {
        bigram_lines.push(Line::from(Span::styled(
            "Insufficient repeated transitions.",
            Style::default().fg(theme.muted),
        )));
    } else {
        for ((c1, c2), avg_ms) in summary.slowest_bigrams.iter().take(4) {
            let text = format!(
                "{} → {}   {:.0}ms",
                display_char(*c1),
                display_char(*c2),
                avg_ms
            );
            bigram_lines.push(Line::styled(text, Style::default().fg(theme.accent)));
        }
    }
    let bigram_para = Paragraph::new(bigram_lines).block(theme.block("Slowest bigrams"));
    frame.render_widget(bigram_para, right_rows[0]);

    // Mistake Substitutions
    let mut mistake_lines: Vec<Line> = Vec::new();
    if summary.mistake_counts.is_empty() {
        mistake_lines.push(Line::from(Span::styled(
            if summary.total_keystrokes == 0 {
                "No input recorded."
            } else {
                "No mistakes recorded."
            },
            Style::default()
                .fg(theme.correct)
                .add_modifier(Modifier::BOLD),
        )));
    } else {
        for ((exp, act), count) in summary.mistake_counts.iter().take(4) {
            mistake_lines.push(Line::styled(
                format!("{} → {}   ×{count}", display_char(*exp), display_char(*act)),
                Style::default().fg(theme.error),
            ));
        }
    }
    let mistake_para = Paragraph::new(mistake_lines).block(theme.block("Mistake Substitutions"));
    frame.render_widget(mistake_para, right_rows[1]);

    let mut transitions: Vec<_> = summary.transitions.iter().collect();
    transitions.sort_by_key(|(class, _)| class.label());
    let text = transitions
        .iter()
        .filter_map(|(class, timing)| {
            timing
                .average()
                .map(|avg| format!("{} {:.0}ms", class.label(), avg))
        })
        .collect::<Vec<_>>()
        .join("  •  ");
    frame.render_widget(
        Paragraph::new(if text.is_empty() {
            "Transition sample pending".into()
        } else {
            text
        })
        .wrap(ratatui::widgets::Wrap { trim: true })
        .style(Style::default().fg(theme.muted)),
        rows[2],
    );
}

fn display_char(c: char) -> String {
    match c {
        ' ' => "␣".into(),
        '\n' => "↵".into(),
        _ => c.to_string(),
    }
}
