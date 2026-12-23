//! Historical keyboard heatmap. Each completed session contributes once.

use crate::{
    app::{App, HeatmapMode},
    finger::{heatmap_rows, unshift_char, ThumbPreference, TypingEngine},
    theme::Theme,
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Wrap},
    Frame,
};
use std::collections::HashMap;

#[derive(Default)]
pub struct KeyAggregate {
    pub keystrokes: u64,
    pub errors: u64,
    pub legacy_errors: u64,
    pub substitutions: HashMap<char, u64>,
}

impl KeyAggregate {
    fn accuracy(&self) -> Option<f64> {
        (self.keystrokes > 0).then(|| {
            self.keystrokes.saturating_sub(self.errors) as f64 / self.keystrokes as f64 * 100.0
        })
    }
}

// Older records encoded single-character pairs with delimiters. Read the
// fixed-width characters before separators so punctuation is preserved.
fn legacy_mistakes(text: &str) -> Vec<(char, char, u64)> {
    let mut chars = text.chars().peekable();
    let mut pairs = Vec::new();
    while let Some(expected) = chars.next() {
        if chars.next() != Some('-') || chars.next() != Some('>') {
            break;
        }
        let Some(actual) = chars.next() else {
            break;
        };
        if chars.next() != Some(':') {
            break;
        }
        let mut count = String::new();
        while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
            count.push(chars.next().unwrap());
        }
        let Ok(count) = count.parse() else {
            break;
        };
        pairs.push((expected, actual, count));
        if chars.next() != Some(';') {
            break;
        }
    }
    pairs
}

pub fn aggregate_key_stats(app: &App) -> HashMap<char, KeyAggregate> {
    let mut stats: HashMap<char, KeyAggregate> = HashMap::new();
    for session in app.filtered_sessions() {
        if session.layout.is_some() && !session.matches_layout(app.heatmap_layout()) {
            continue;
        }
        for (&key, source) in &session.key_stats {
            let entry = stats.entry(key).or_default();
            entry.keystrokes += source.keystrokes;
            entry.errors += source.errors;
            for (&actual, &count) in &source.substitutions {
                *entry.substitutions.entry(actual).or_default() += count;
            }
        }
        if session.key_stats.is_empty() {
            for (expected, actual, count) in
                legacy_mistakes(session.top_mistakes.as_deref().unwrap_or_default())
            {
                let entry = stats.entry(unshift_char(expected).0).or_default();
                entry.legacy_errors += count;
                *entry.substitutions.entry(actual).or_default() += count;
            }
        }
    }
    stats
}

fn char_label(c: char) -> String {
    match c {
        ' ' => "Space".into(),
        '\n' => "Enter".into(),
        c if c.is_control() => c.escape_default().to_string(),
        _ => c.to_string(),
    }
}

pub fn draw_keyboard_heatmap(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let stats = aggregate_key_stats(app);
    let wide = area.width >= 72;
    let chunks = Layout::horizontal([
        Constraint::Length(if wide { 44 } else { 32 }),
        Constraint::Min(0),
    ])
    .split(area);
    let rows = heatmap_rows(app.heatmap_layout());
    let max_errors = stats
        .values()
        .map(|s| s.errors + s.legacy_errors)
        .max()
        .unwrap_or(1)
        .max(1);
    let max_keys = stats
        .values()
        .map(|s| s.keystrokes)
        .max()
        .unwrap_or(1)
        .max(1);
    let empty = KeyAggregate::default();
    let mut lines = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let mut spans = vec![Span::raw(" ".repeat(index.min(2)))];
        for &c in row {
            let agg = stats.get(&c).unwrap_or(&empty);
            let selected = c == app.selected_heatmap_key;
            let color = match app.heatmap_mode {
                HeatmapMode::FingerAccuracy => match agg.accuracy() {
                    Some(acc) if acc >= 95.0 => theme.correct,
                    Some(acc) if acc >= 90.0 => theme.warning,
                    Some(_) => theme.error,
                    None => theme.muted,
                },
                HeatmapMode::KeyErrors => {
                    let count = agg.errors + agg.legacy_errors;
                    if count == 0 {
                        theme.muted
                    } else if count as f64 / max_errors as f64 >= 0.66 {
                        theme.error
                    } else {
                        theme.warning
                    }
                }
                HeatmapMode::KeystrokeLoad => {
                    if agg.keystrokes == 0 {
                        theme.muted
                    } else if agg.keystrokes as f64 / max_keys as f64 >= 0.66 {
                        theme.accent
                    } else {
                        theme.title
                    }
                }
            };
            let name = match c {
                ' ' => "SPACE".into(),
                '\n' => "↵".into(),
                c => c.to_ascii_uppercase().to_string(),
            };
            let style = if selected {
                Style::default()
                    .fg(theme.cursor_fg)
                    .bg(theme.cursor_bg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(color)
            };
            spans.push(Span::styled(
                if selected {
                    format!("[{name}]")
                } else if wide {
                    format!(" {name} ")
                } else {
                    format!("{name} ")
                },
                style,
            ));
        }
        lines.push(Line::from(spans));
    }
    let legend = match app.heatmap_mode {
        HeatmapMode::FingerAccuracy => "Green ≥95%  Red <90%  Gray unknown",
        HeatmapMode::KeyErrors => "Red high errors  Gray none recorded",
        HeatmapMode::KeystrokeLoad => "Bright heavy load  Gray unknown/unused",
    };
    lines.push(Line::styled(legend, Style::default().fg(theme.muted)));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(theme.block(format!(
                "{:?} • {}",
                app.heatmap_layout(),
                app.heatmap_mode.label()
            ))),
        chunks[0],
    );
    let key = app.selected_heatmap_key;
    let agg = stats.get(&key).unwrap_or(&empty);
    let engine = TypingEngine::new_with_options(app.heatmap_layout(), app.thumb_preference);
    let finger = if key == ' ' && app.thumb_preference == ThumbPreference::AutoAlternate {
        "Either thumb".into()
    } else {
        engine
            .finger_for(key)
            .map_or_else(|| "Unknown".into(), |finger| finger.to_string())
    };
    let mut subs: Vec<_> = agg.substitutions.iter().collect();
    subs.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    let substitutions = subs
        .iter()
        .take(5)
        .map(|(c, n)| format!("{} ×{n}", char_label(**c)))
        .collect::<Vec<_>>()
        .join("  ");
    let lines = vec![
        Line::styled(
            format!("{}  •  {}", char_label(key), finger),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Line::from(format!(
            "Accuracy {}   Keys {}",
            super::percent(agg.accuracy()),
            agg.keystrokes
        )),
        Line::from(format!(
            "Errors {}   Legacy ≥{}",
            agg.errors, agg.legacy_errors
        )),
        Line::from(if substitutions.is_empty() {
            "Substitutions: —".into()
        } else {
            format!("Substitutions: {substitutions}")
        }),
        Line::styled(
            "Older records have unknown key totals.",
            Style::default().fg(theme.muted),
        ),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .block(theme.block("Key inspector")),
        chunks[1],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn punctuation_legacy_pairs() {
        assert_eq!(
            legacy_mistakes(";->::3;:->;:2;--> >:1"),
            vec![(';', ':', 3), (':', ';', 2)]
        );
        assert_eq!(
            legacy_mistakes(";->;:2;:->::3"),
            vec![(';', ';', 2), (':', ':', 3)]
        );
    }
}
