//! Scrollable history with a viewport-sized table and selected-session details.
use crate::{app::App, persistence::SessionSnapshot, theme::Theme};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    widgets::{Cell, Paragraph, Row, Table, TableState, Wrap},
    Frame,
};

pub fn format_unix_timestamp(ts: u64) -> String {
    i64::try_from(ts)
        .ok()
        .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
        .map_or_else(
            || "—".into(),
            |date| date.format("%Y-%m-%d %H:%M").to_string(),
        )
}

fn details(s: &SessionSnapshot) -> String {
    let number = |n: Option<u64>| n.map_or_else(|| "—".into(), |n| n.to_string());
    let time = s
        .session_duration_secs
        .map_or_else(|| "—".into(), |n| format!("{n:.1}s"));
    let iki = s
        .avg_iki_ms
        .map_or_else(|| "—".into(), |n| format!("{n:.0}ms"));
    let layout = s
        .layout
        .map_or_else(|| "Legacy / unknown layout".into(), |l| format!("{l:?}"));
    format!(
        "{} • {} • {layout}\nTime {time} • IKI {iki} • Rhythm {}\nKeys {} • Errors {} • Raw {} WPM",
        s.level.as_deref().unwrap_or("—"),
        s.training_mode.as_deref().unwrap_or("—"),
        super::percent(s.consistency_pct),
        number(s.total_keystrokes),
        number(s.error_count),
        s.raw_wpm.map_or_else(|| "—".into(), |v| format!("{v:.1}"))
    )
}

pub fn draw_history_table(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    let filtered = app.filtered_sessions();
    if filtered.is_empty() {
        frame.render_widget(
            Paragraph::new("No sessions match these filters.")
                .block(theme.block("Session history")),
            area,
        );
        return;
    }
    let count = filtered.len();
    let chunks = Layout::vertical([Constraint::Min(4), Constraint::Length(5)]).split(area);
    let page = chunks[0].height.saturating_sub(3).max(1) as usize;
    let selected = app
        .history_table_state
        .selected()
        .unwrap_or(0)
        .min(count - 1);
    let mut first = app
        .history_table_state
        .offset()
        .min(count.saturating_sub(page));
    if selected < first {
        first = selected;
    }
    if selected >= first + page {
        first = selected + 1 - page;
    }
    let rows = filtered
        .iter()
        .rev()
        .skip(first)
        .take(page)
        .enumerate()
        .map(|(index, s)| {
            let acc = s.accuracy();
            Row::new(vec![
                Cell::from((count - first - index).to_string()),
                Cell::from(format_unix_timestamp(s.timestamp)),
                Cell::from(s.training_mode.as_deref().unwrap_or("—")),
                Cell::from(format!("{:.1}", s.wpm)),
                Cell::from(super::percent(acc)).style(Style::default().fg(match acc {
                    Some(a) if a >= 95.0 => theme.correct,
                    Some(a) if a >= 90.0 => theme.warning,
                    Some(_) => theme.error,
                    None => theme.muted,
                })),
            ])
        });
    let table = Table::new(
        rows,
        [
            Constraint::Length(5),
            Constraint::Length(16),
            Constraint::Min(12),
            Constraint::Length(8),
            Constraint::Length(8),
        ],
    )
    .header(
        Row::new(["#", "Date (UTC)", "Mode", "WPM", "Acc"]).style(
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
    )
    .block(theme.block(format!("Session history • {} of {count}", selected + 1)))
    .row_highlight_style(
        Style::default()
            .bg(theme.accent)
            .fg(theme.cursor_fg)
            .add_modifier(Modifier::BOLD),
    )
    .highlight_symbol("› ");
    let mut local = TableState::default().with_selected(Some(selected - first));
    frame.render_stateful_widget(table, chunks[0], &mut local);
    frame.render_widget(
        Paragraph::new(details(filtered[count - 1 - selected]))
            .wrap(Wrap { trim: true })
            .block(theme.block("Selected round")),
        chunks[1],
    );
    drop(filtered);
    app.history_table_state.select(Some(selected));
    *app.history_table_state.offset_mut() = first;
    app.history_page_size = page;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_format_unix_timestamp() {
        assert_eq!(format_unix_timestamp(0), "1970-01-01 00:00");
        assert_eq!(
            format_unix_timestamp(86400 + 14 * 3600 + 30 * 60),
            "1970-01-02 14:30"
        );
    }
}
