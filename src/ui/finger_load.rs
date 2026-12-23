//! Measured per-finger workload, accuracy and latency across filtered rounds.
use crate::{app::App, engine::latency::TimingStat, finger::Finger, theme::Theme};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    widgets::{Cell, Paragraph, Row, Table, Wrap},
    Frame,
};

#[derive(Default)]
struct Totals {
    keys: u64,
    errors: u64,
    timing: TimingStat,
    legacy_sum: f64,
    legacy_count: usize,
}

pub fn draw_finger_load(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let mut stats: [Totals; 10] = std::array::from_fn(|_| Totals::default());
    for session in app.filtered_sessions() {
        for (index, finger) in Finger::ALL.iter().enumerate() {
            let stat = &mut stats[index];
            stat.keys += session
                .finger_keystrokes
                .get(finger.as_key())
                .copied()
                .unwrap_or(0);
            stat.errors += session
                .finger_errors
                .get(finger.as_key())
                .copied()
                .unwrap_or(0);
            if session.finger_keystrokes.is_empty() {
                if let Some(&accuracy) = session
                    .finger_accuracy
                    .get(finger.as_key())
                    .filter(|a| (0.0..=100.0).contains(*a))
                {
                    stat.legacy_sum += accuracy;
                    stat.legacy_count += 1;
                }
            }
            if let Some(timing) = session.finger_timing.get(finger) {
                stat.timing.merge(timing);
            }
        }
    }
    let total: u64 = stats.iter().map(|stat| stat.keys).sum();
    let rows = Finger::ALL.iter().zip(&stats).map(|(finger, stat)| {
        let share = (total > 0).then(|| stat.keys as f64 / total as f64);
        let acc = (stat.keys > 0)
            .then(|| stat.keys.saturating_sub(stat.errors) as f64 / stat.keys as f64 * 100.0);
        let legacy = stat.keys == 0 && stat.legacy_count > 0;
        let accuracy_label = if legacy {
            format!("~{:.1}%", stat.legacy_sum / stat.legacy_count as f64)
        } else {
            super::percent(acc)
        };
        let bar_width: usize = if area.width >= 80 { 10 } else { 6 };
        let filled = (share.unwrap_or(0.0) * bar_width as f64).round() as usize;
        let bar = format!(
            "{}{}",
            "█".repeat(filled),
            "░".repeat(bar_width.saturating_sub(filled))
        );
        Row::new(vec![
            Cell::from(finger.to_string()),
            Cell::from(format!(
                "{bar} {}",
                super::percent(share.map(|ratio| ratio * 100.0))
            )),
            Cell::from(if legacy {
                "—".into()
            } else {
                stat.keys.to_string()
            }),
            Cell::from(accuracy_label).style(Style::default().fg(match acc {
                Some(a) if a >= 95.0 => theme.correct,
                Some(a) if a >= 90.0 => theme.warning,
                Some(_) => theme.error,
                None => theme.muted,
            })),
            Cell::from(if legacy {
                "—".into()
            } else {
                stat.errors.to_string()
            }),
            Cell::from(
                stat.timing
                    .average()
                    .map_or_else(|| "—".into(), |ms| format!("{ms:.0}ms")),
            ),
        ])
    });
    let compact = area.height < 13;
    let chunks = Layout::vertical([
        Constraint::Length(if compact { 11 } else { 13 }),
        Constraint::Min(0),
    ])
    .split(area);
    let mut table = Table::new(
        rows,
        [
            Constraint::Length(12),
            Constraint::Min(12),
            Constraint::Length(5),
            Constraint::Length(7),
            Constraint::Length(6),
            Constraint::Length(7),
        ],
    )
    .header(
        Row::new(["Finger", "Load share", "Keys", "Acc", "Errors", "Avg IKI"]).style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
    );
    if !compact {
        table = table.block(theme.block("Finger workload & precision"));
    }
    frame.render_widget(table, chunks[0]);
    let left: u64 = stats[..5].iter().map(|s| s.keys).sum();
    let worst = Finger::ALL
        .iter()
        .zip(&stats)
        .filter(|(_, s)| s.keys > 0 && s.errors > 0)
        .max_by(|(_, a), (_, b)| {
            (a.errors as f64 / a.keys as f64).total_cmp(&(b.errors as f64 / b.keys as f64))
        });
    let text = if total == 0 {
        if stats.iter().any(|stat| stat.legacy_count > 0) {
            "~ Older accuracy values have unknown stroke counts.".into()
        } else {
            "No measured finger data for these filters.".into()
        }
    } else {
        let left_share = left as f64 / total as f64 * 100.0;
        format!(
            "Left {left_share:.1}%  •  Right {:.1}%\n{}",
            100.0 - left_share,
            worst.map_or_else(
                || "No recorded finger errors.".into(),
                |(finger, _)| format!("Practice focus: {finger}")
            )
        )
    };
    frame.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: true })
            .style(Style::default().fg(theme.accent)),
        chunks[1],
    );
}
