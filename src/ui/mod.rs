//! Terminal rendering. Only the history viewport updates navigation state.

use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Gauge, Paragraph, Tabs, Wrap},
    Frame,
};

use crate::app::{App, DashboardTab, Mode, SetupField, ERROR_FLASH_DURATION};
use crate::theme::Theme;

pub mod debrief;
pub mod finger_load;
pub mod history_table;
pub mod keyboard_heatmap;
pub mod keyboard_live;
pub mod levels;
pub mod metronome;
pub mod trends;

pub const MIN_WIDTH: u16 = 60;
pub const MIN_HEIGHT: u16 = 20;

pub fn draw(frame: &mut Frame, app: &mut App) {
    let size = frame.area();
    let theme = app.theme();
    if size.width < MIN_WIDTH || size.height < MIN_HEIGHT {
        let msg = format!("Resize to at least {MIN_WIDTH} × {MIN_HEIGHT} to practice.\nEsc: back  •  Ctrl+C: quit");
        frame.render_widget(
            Paragraph::new(msg)
                .alignment(Alignment::Center)
                .style(Style::default().fg(theme.warning)),
            size,
        );
        return;
    }
    let notice = app
        .history_error
        .as_ref()
        .or(app.settings_error.as_ref())
        .or(app.history_warning.as_ref())
        .or(app.status_message.as_ref());
    let footer_height = if notice.is_some() { 3 } else { 2 };
    let chunks = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(footer_height),
    ])
    .split(size);
    draw_header(frame, chunks[0], app, &theme);
    match app.mode {
        Mode::Consent => draw_consent(frame, chunks[1], &theme),
        Mode::Setup => draw_setup(frame, chunks[1], app, &theme),
        Mode::Typing => draw_typing(frame, chunks[1], app, &theme),
        Mode::Debrief => debrief::draw_debrief(frame, chunks[1], app, &theme),
        Mode::Dashboard => draw_dashboard(frame, chunks[1], app, &theme),
    }
    draw_footer(frame, chunks[2], app, &theme);
}

pub fn percent(value: Option<f64>) -> String {
    value.map_or_else(|| "—".into(), |value| format!("{value:.1}%"))
}

/// Computes a `Rect` of exactly `height` rows, horizontally centered at
/// `percent_x`% of `area`'s width, and vertically centered within `area`.
/// The standard ratatui "centered box" recipe.
fn centered_rect(percent_x: u16, height: u16, area: Rect) -> Rect {
    let height = height.min(area.height);
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(0),
            Constraint::Length(height),
            Constraint::Min(0),
        ])
        .split(area);
    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1]);
    horizontal[1]
}

const YUBI_ASCII_LOGO: &[&str] = &[
    "██╗   ██╗██╗   ██╗██████╗ ██╗",
    "╚██╗ ██╔╝██║   ██║██╔══██╗██║",
    " ╚████╔╝ ██║   ██║██████╔╝██║",
    "  ╚██╔╝  ██║   ██║██╔══██╗██║",
    "   ██║   ╚██████╔╝██████╔╝██║",
    "   ╚═╝    ╚═════╝ ╚═════╝ ╚═╝",
];

fn draw_header(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let title = match app.mode {
        Mode::Consent => "Welcome",
        Mode::Setup => "Setup",
        Mode::Typing => "Practice",
        Mode::Debrief => "Round debrief",
        Mode::Dashboard => "Progress dashboard",
    };
    let detail = match app.mode {
        Mode::Typing => format!("{}  •  {}", app.layout.label(), app.round_length.label()),
        Mode::Setup => format!(
            "{}  •  {}",
            if app.track_progress == Some(true) {
                "Tracking on"
            } else {
                "Tracking off"
            },
            app.theme_id.label()
        ),
        _ => app.theme_id.label().to_string(),
    };
    let line = Line::from(vec![
        Span::styled(
            " YUBI ",
            Style::default()
                .fg(theme.cursor_fg)
                .bg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  {title}  "),
            Style::default()
                .fg(theme.title)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(detail, Style::default().fg(theme.muted)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_footer(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let controls = match app.mode {
        Mode::Consent => "[y] Save progress   [n] Practice locally   [Esc] Quit",
        Mode::Setup => "[↑↓/Tab] Focus  [←→] Change  [Enter] Start  [d] Dashboard\n[p] Tracking  [F2] Theme  [Esc] Quit  [s] Retry save",
        Mode::Typing => "[Backspace] Correct  [Ctrl+W] Delete word  [Ctrl+R] Restart  [Esc] Cancel",
        Mode::Debrief => "[r] Retry  [w] Weak-finger drill  [Enter] Next  [Tab] Dashboard  [Esc] Setup",
        Mode::Dashboard => match app.dashboard_tab {
            DashboardTab::KeyboardHeatmap => "[1–5] Tab  [t/l/m/k] Filter  [h] Heatmap  [↑↓←→] Key  [Esc] Setup  [q] Quit",
            DashboardTab::SessionHistory => "[1–5] Tab  [t/l/m/k] Filter  [↑↓/PgUp/PgDn] Scroll  [Home/End] Jump\n[Esc] Setup  [s] Retry save  [q] Quit",
            _ => "[1–5/Tab] View  [t/l/m/k] Filter  [Esc] Setup  [s] Retry save  [q] Quit",
        },
    };
    let warning = app
        .history_error
        .as_ref()
        .or(app.settings_error.as_ref())
        .or(app.history_warning.as_ref());
    let notice = warning.or(app.status_message.as_ref());
    let parts = Layout::vertical([
        Constraint::Min(0),
        Constraint::Length(u16::from(notice.is_some())),
    ])
    .split(area);
    frame.render_widget(
        Paragraph::new(controls)
            .wrap(Wrap { trim: true })
            .style(Style::default().fg(theme.muted)),
        parts[0],
    );
    if let Some(notice) = notice {
        frame.render_widget(
            Paragraph::new(notice.as_str()).style(Style::default().fg(if warning.is_some() {
                theme.warning
            } else {
                theme.accent
            })),
            parts[1],
        );
    }
}

fn draw_consent(frame: &mut Frame, area: Rect, theme: &Theme) {
    let chunks = Layout::vertical([Constraint::Length(7), Constraint::Min(0)]).split(area);
    let logo: Vec<Line> = YUBI_ASCII_LOGO
        .iter()
        .map(|line| Line::styled(*line, Style::default().fg(theme.accent)))
        .collect();
    frame.render_widget(Paragraph::new(logo).alignment(Alignment::Center), chunks[0]);
    let panel = centered_rect(92, 9, chunks[1]);
    let lines = vec![
        Line::from("Save progress across sessions?"),
        Line::from(""),
        Line::from("Yubi stores round statistics on your computer when tracking is on."),
        Line::from("With tracking off, practice and analytics work in memory."),
        Line::from("Preferences are saved locally. Toggle tracking in Setup with p."),
        Line::from(""),
        Line::styled(
            "[y] Enable tracking        [n] Practice without saving",
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true })
            .block(theme.block("Progress tracking")),
        panel,
    );
}

fn draw_setup(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let show_logo = area.height >= 28;
    let chunks = Layout::vertical([
        Constraint::Length(if show_logo { 7 } else { 2 }),
        Constraint::Min(0),
    ])
    .split(area);
    if show_logo {
        let logo: Vec<Line> = YUBI_ASCII_LOGO
            .iter()
            .map(|line| Line::styled(*line, Style::default().fg(theme.accent)))
            .collect();
        frame.render_widget(Paragraph::new(logo).alignment(Alignment::Center), chunks[0]);
    } else {
        frame.render_widget(
            Paragraph::new("Choose your practice settings")
                .alignment(Alignment::Center)
                .style(Style::default().fg(theme.title)),
            chunks[0],
        );
    }
    let values = [
        (
            SetupField::Domain,
            "Practice",
            app.practice_domain.label().to_string(),
        ),
        (
            SetupField::TopicOrTraining,
            if app.practice_domain == crate::app::PracticeDomain::RustCode {
                "Rust topic"
            } else {
                "Training"
            },
            if app.practice_domain == crate::app::PracticeDomain::RustCode {
                app.rust_topic.label().into()
            } else {
                app.training_mode.label().into()
            },
        ),
        (
            SetupField::Level,
            "Difficulty",
            app.level.label_for_domain(app.practice_domain).into(),
        ),
        (
            SetupField::Length,
            "Duration",
            app.round_length.label().into(),
        ),
        (SetupField::Layout, "Keyboard", app.layout.label().into()),
        (
            SetupField::Thumb,
            "Spacebar",
            app.thumb_preference.label().into(),
        ),
        (
            SetupField::Pacer,
            "Ghost pacer",
            app.ghost_pacer.mode.label(),
        ),
    ];
    let panel = centered_rect(if area.width >= 100 { 76 } else { 96 }, 16, chunks[1]);
    let block = theme.block("Round configuration");
    let inner = block.inner(panel);
    frame.render_widget(block, panel);
    let row_height = if inner.height >= 14 { 2 } else { 1 };
    for (index, (field, label, value)) in values.iter().enumerate() {
        let selected = *field == app.setup_focus;
        let row = Rect::new(
            inner.x,
            inner.y + index as u16 * row_height,
            inner.width,
            row_height.min(inner.height.saturating_sub(index as u16 * row_height)),
        );
        let marker = if selected { " ▸ " } else { "   " };
        let label_style = Style::default().fg(if selected { theme.accent } else { theme.muted });
        let value_style = if selected {
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.untyped_current_word)
        };
        let line = Line::from(vec![
            Span::styled(format!("{marker}{label:<11}"), label_style),
            Span::styled(if selected { "‹ " } else { "  " }, value_style),
            Span::styled(value.as_str(), value_style),
            Span::styled(if selected { " ›" } else { "" }, value_style),
        ]);
        frame.render_widget(Paragraph::new(line).wrap(Wrap { trim: false }), row);
    }
}

// ---------------------------------------------------------------------
// Typing view
// ---------------------------------------------------------------------

/// Finds the `[start, end)` char-index bounds of the word containing
/// `cursor`, used to dim everything except the word currently being typed.
fn current_word_bounds(target: &[char], cursor: usize) -> (usize, usize) {
    if target.is_empty() {
        return (0, 0);
    }
    let idx = cursor.min(target.len() - 1);
    let mut start = idx;
    while start > 0 && target[start - 1] != ' ' && target[start - 1] != '\n' {
        start -= 1;
    }
    let mut end = idx;
    while end < target.len() && target[end] != ' ' && target[end] != '\n' {
        end += 1;
    }
    (start, end)
}

fn draw_typing(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let full_keyboard = area.height >= 25 && area.width >= 80;
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(4),
        Constraint::Length(3),
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Length(if full_keyboard { 8 } else { 2 }),
    ])
    .split(area);
    draw_next_finger_hint(frame, rows[0], app, theme);
    draw_target_text(frame, rows[1], app, theme);
    draw_progress_gauge(frame, rows[2], app, theme);
    metronome::draw_cadence_metronome(frame, rows[3], app, theme);
    draw_live_stats(frame, rows[4], app, theme);
    keyboard_live::draw_live_keyboard(frame, rows[5], app, theme);
}

/// Wrap the prompt and locate the cursor with the same row ranges used for rendering.
fn target_rows(target: &[char], width: usize) -> Vec<std::ops::Range<usize>> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut start = 0;
    while start < target.len() {
        let mut end = start;
        let mut col = 0;
        let mut boundary = None;
        while end < target.len() {
            let c = target[end];
            let char_width = unicode_width::UnicodeWidthChar::width(c)
                .unwrap_or(1)
                .max(1);
            if col + char_width > width && end > start {
                if let Some(last) = boundary {
                    end = last;
                }
                break;
            }
            end += 1;
            col += char_width;
            if c == '\n' {
                break;
            }
            if c == ' ' && target[start..end].iter().any(|&ch| ch != ' ') {
                boundary = Some(end);
            }
        }
        rows.push(start..end);
        start = end;
    }
    if rows.is_empty() {
        rows.push(0..0);
    }
    rows
}

#[cfg(test)]
fn cursor_line_and_total_lines(target: &[char], cursor: usize, width: usize) -> (u16, u16) {
    let rows = target_rows(target, width);
    let cursor_row = rows
        .iter()
        .position(|r| r.contains(&cursor))
        .unwrap_or(rows.len() - 1);
    (cursor_row as u16, rows.len() as u16)
}

fn draw_next_finger_hint(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let prev_char = if !app.typed.is_empty() {
        app.typed.last().map(|t| t.expected)
    } else {
        None
    };
    let text = match app.target.get(app.typed.len()) {
        Some(c) => match app.engine.finger_for_context(*c, prev_char) {
            Some(f) => format!("Next finger: {f}"),
            None => "Next finger: —".to_string(),
        },
        None => "Round complete!".to_string(),
    };
    let para = Paragraph::new(text).alignment(Alignment::Center).style(
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD),
    );
    frame.render_widget(para, area);
}

fn draw_target_text(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let cursor = app.typed.len();
    let (word_start, word_end) = current_word_bounds(&app.target, cursor);
    let rust = app.practice_domain == crate::app::PracticeDomain::RustCode;
    let gutter = if rust && area.width >= 14 { 4 } else { 0 };
    let title = if app.ghost_pacer.is_active() {
        format!("Practice text • Pacer {}", app.ghost_pacer.mode.label())
    } else {
        "Practice text".into()
    };
    let block = theme.block(title);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width <= gutter || inner.height == 0 {
        return;
    }
    let rows = target_rows(&app.target, (inner.width - gutter) as usize);
    let cursor_row = rows
        .iter()
        .position(|r| r.contains(&cursor))
        .unwrap_or(rows.len() - 1);
    let visible = inner.height as usize;
    let start = cursor_row
        .saturating_sub(visible / 2)
        .min(rows.len().saturating_sub(visible));
    let ghost_idx = app.ghost_pacer.is_active().then(|| app.ghost_position().0);
    let mut lines = Vec::with_capacity(visible.min(rows.len()));
    for range in rows.iter().skip(start).take(visible) {
        let mut spans = Vec::new();
        if gutter > 0 {
            spans.push(Span::raw("    "));
        }
        for i in range.clone() {
            let expected = app.target[i];
            let mut style = if let Some(typed) = app.typed.get(i) {
                if typed.automatic {
                    Style::default().fg(theme.muted)
                } else if typed.is_correct() {
                    Style::default().fg(theme.correct)
                } else if typed.at.elapsed() < ERROR_FLASH_DURATION {
                    Style::default()
                        .fg(Color::White)
                        .bg(theme.error_flash_bg)
                        .add_modifier(Modifier::UNDERLINED)
                } else {
                    Style::default()
                        .fg(theme.error)
                        .add_modifier(Modifier::UNDERLINED)
                }
            } else if i == cursor {
                Style::default().fg(theme.cursor_fg).bg(theme.cursor_bg)
            } else if (word_start..word_end).contains(&i) {
                Style::default().fg(theme.untyped_current_word)
            } else {
                Style::default().fg(theme.untyped)
            };
            if ghost_idx == Some(i) {
                style = style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
            }
            let shown = if expected == '\n' {
                if i == cursor || app.typed.get(i).is_some_and(|t| !t.is_correct()) {
                    '↵'
                } else {
                    ' '
                }
            } else {
                expected
            };
            spans.push(Span::styled(shown.to_string(), style));
        }
        lines.push(Line::from(spans));
    }
    let text_area = if rows.len() <= visible {
        Rect::new(
            inner.x,
            inner.y + (inner.height - rows.len() as u16) / 2,
            inner.width,
            rows.len() as u16,
        )
    } else {
        inner
    };
    frame.render_widget(
        Paragraph::new(lines).alignment(if rust {
            Alignment::Left
        } else {
            Alignment::Center
        }),
        text_area,
    );
}

fn draw_progress_gauge(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    if let Some(limit) = app.round_length.timed_duration_secs() {
        let elapsed = app.session_start.elapsed().as_secs_f64();
        let remaining = (limit - elapsed).max(0.0);
        let pct = ((elapsed / limit) * 100.0).clamp(0.0, 100.0).round() as u16;
        let title = format!("Time Remaining: {:.1}s / {:.0}s", remaining, limit);
        let gauge = Gauge::default()
            .block(theme.block(&title))
            .gauge_style(Style::default().fg(theme.accent))
            .percent(pct.min(100));
        frame.render_widget(gauge, area);
    } else {
        let pct = if app.target.is_empty() {
            0
        } else {
            ((app.typed.len() as f64 / app.target.len() as f64) * 100.0).round() as u16
        };
        let gauge = Gauge::default()
            .block(theme.block("Progress"))
            .gauge_style(Style::default().fg(theme.accent))
            .percent(pct.min(100));
        frame.render_widget(gauge, area);
    }
}

fn draw_live_stats(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let wpm = app.current_wpm();
    let attempts = app.latency_engine.logs.len();
    let errors = app.attempt_errors();
    let accuracy = (attempts > 0).then(|| (attempts - errors) as f64 / attempts as f64 * 100.0);
    let pace = if app.ghost_pacer.is_active() {
        if area.width >= 76 {
            format!(
                "  Pace {:+.1} ({:+})",
                app.ghost_pacer.delta_wpm(wpm),
                app.ghost_pacer
                    .delta_chars(app.correct_characters(), app.ghost_position().1)
            )
        } else {
            format!(" Δ{:+.1}", app.ghost_pacer.delta_wpm(wpm))
        }
    } else {
        String::new()
    };
    let line = format!(
        "{wpm:.1} WPM   Acc {}   Keys {attempts}   Err {errors}{pace}",
        percent(accuracy)
    );
    frame.render_widget(
        Paragraph::new(line)
            .alignment(Alignment::Center)
            .block(theme.block("Live results")),
        area,
    );
}

// ---------------------------------------------------------------------
// Dashboard
// ---------------------------------------------------------------------

fn draw_dashboard(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Summary and filters
            Constraint::Length(1), // Navigation tabs
            Constraint::Min(0),    // Active Tab Content
        ])
        .split(area);

    draw_dashboard_header(frame, rows[0], app, theme);
    draw_dashboard_tabs(frame, rows[1], app, theme);

    match app.dashboard_tab {
        DashboardTab::Trends => trends::draw_trends(frame, rows[2], app, theme),
        DashboardTab::KeyboardHeatmap => {
            keyboard_heatmap::draw_keyboard_heatmap(frame, rows[2], app, theme)
        }
        DashboardTab::FingerLoad => finger_load::draw_finger_load(frame, rows[2], app, theme),
        DashboardTab::LevelComparison => levels::draw_levels(frame, rows[2], app, theme),
        DashboardTab::SessionHistory => {
            history_table::draw_history_table(frame, rows[2], app, theme)
        }
    }
}

fn draw_dashboard_header(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let sum = app.filtered_summary();
    let layout = app
        .layout_filter
        .map(|layout| format!("{layout:?}"))
        .unwrap_or_else(|| "All".into());
    let time = app.time_filter.label();
    let level = app.level_filter.label();
    let mode = match app.mode_filter {
        crate::app::ModeFilter::BigramLadder => "Bigram",
        crate::app::ModeFilter::CodeSyntax => "Syntax",
        crate::app::ModeFilter::RustCode => "Rust",
        other => other.label(),
    };
    let lines = vec![
        Line::styled(
            format!(
                "Rounds {}/{}   Avg {:.1}   Peak {:.1} WPM   Acc {}",
                sum.count,
                sum.total_count,
                sum.avg_wpm,
                sum.peak_wpm,
                percent(sum.avg_accuracy)
            ),
            Style::default().fg(theme.title),
        ),
        Line::styled(
            format!(
                "Keys {}   Errors {}   ≥90% streak {}{}",
                sum.total_keystrokes,
                sum.total_errors,
                sum.streak_90,
                if sum.legacy_count > 0 {
                    format!("  Legacy {}", sum.legacy_count)
                } else {
                    String::new()
                }
            ),
            Style::default().fg(theme.untyped_current_word),
        ),
        Line::styled(
            format!("[t] {}  [l] {}  [m] {}  [k] {}", time, level, mode, layout),
            Style::default().fg(theme.accent),
        ),
    ];
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_dashboard_tabs(frame: &mut Frame, area: Rect, app: &App, theme: &Theme) {
    let titles: Vec<Line> = DashboardTab::ALL
        .iter()
        .map(|t| {
            Line::from(match t {
                DashboardTab::Trends => "1 Trends",
                DashboardTab::KeyboardHeatmap => "2 Keys",
                DashboardTab::FingerLoad => "3 Fingers",
                DashboardTab::LevelComparison => "4 Levels",
                DashboardTab::SessionHistory => "5 History",
            })
        })
        .collect();
    let idx = app.dashboard_tab.index();
    let tabs = Tabs::new(titles).select(idx).highlight_style(
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD),
    );
    frame.render_widget(tabs, area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    fn render_target_to_string(app: &App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        let theme = app.theme();
        terminal
            .draw(|frame| {
                let area = frame.area();
                draw_target_text(frame, area, app, &theme);
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn test_cursor_line_and_total_lines_calculation() {
        let text = "one two three four five six seven eight nine ten";
        let target: Vec<char> = text.chars().collect();
        let width = 15; // "one two three" is 13 chars, fits line 0. "four five six" is 13 chars, fits line 1.
        let (cur_line_0, total_lines) = cursor_line_and_total_lines(&target, 0, width);
        assert_eq!(cur_line_0, 0);
        assert!(total_lines >= 3);

        // Near the end
        let (cur_line_end, _) = cursor_line_and_total_lines(&target, target.len(), width);
        assert!(cur_line_end >= 2);
    }

    #[test]
    fn test_natural_language_paragraph_is_rendered() {
        let mut app = App::new_test();
        app.practice_domain = crate::app::PracticeDomain::NaturalLanguage;
        app.round_length = crate::app::RoundLength::Words30;
        let paragraph = "Brave frogs bravely gathered fresh berries near the river.";
        app.target = paragraph.chars().collect();

        let rendered = render_target_to_string(&app, 80, 7);
        assert!(
            rendered.contains("Brave frogs bravely"),
            "Natural language paragraph should be visible in rendered buffer:\n{rendered}"
        );
        assert!(
            rendered.contains("berries near the river."),
            "End of natural language paragraph should be visible in rendered buffer:\n{rendered}"
        );
    }

    #[test]
    fn test_rust_drill_final_line_is_rendered() {
        let mut app = App::new_test();
        app.practice_domain = crate::app::PracticeDomain::RustCode;
        app.round_length = crate::app::RoundLength::Words15;
        app.target = "fn main() {\n    let alpha = 1;\n    let omega = 2;\n}"
            .chars()
            .collect();

        let rendered = render_target_to_string(&app, 80, 8);
        assert!(
            rendered.contains("fn main() {"),
            "Missing first Rust line:\n{rendered}"
        );
        assert!(
            rendered.contains("let alpha = 1;"),
            "Missing middle Rust line:\n{rendered}"
        );
        assert!(
            rendered.contains("let omega = 2;"),
            "Missing third Rust line:\n{rendered}"
        );
        assert!(
            rendered.contains("    }"),
            "Missing final closing brace line:\n{rendered}"
        );
    }

    #[test]
    fn test_timed_sprint_paragraph_stays_visible_after_slice_advance() {
        let mut app = App::new_test();
        app.practice_domain = crate::app::PracticeDomain::NaturalLanguage;
        app.round_length = crate::app::RoundLength::Sprint15;
        let text = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen";
        app.target = text.chars().collect();
        for &c in &app.target[..65] {
            app.typed.push(crate::app::TypedChar {
                expected: c,
                actual: c,
                at: std::time::Instant::now(),
                automatic: false,
            });
        }

        let rendered = render_target_to_string(&app, 60, 5);
        assert!(
            rendered.contains("sixteen"),
            "Upcoming text in timed sprint should remain visible:\n{rendered}"
        );
    }
}

#[cfg(test)]
mod screen_tests {
    use super::*;
    use crate::{
        app::{PracticeDomain, RoundLength},
        engine::pacer::PacerMode,
    };
    use ratatui::{backend::TestBackend, Terminal};

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        buffer
            .content()
            .chunks(width as usize)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn all_screens_render_at_supported_sizes() {
        let mut app = App::new_test();
        app.set_pacer_mode(PacerMode::Target(120));
        app.mode = Mode::Setup;
        for (width, height) in [(60, 20), (80, 24), (100, 35), (160, 45)] {
            let screen = render(&mut app, width, height);
            assert!(
                screen.contains("120 WPM"),
                "pacer clipped at {width}x{height}\n{screen}"
            );
        }
        app.practice_domain = PracticeDomain::RustCode;
        app.round_length = RoundLength::Words10;
        app.start_new_round();
        let screen = render(&mut app, 80, 24);
        assert!(
            screen.contains("KEY:"),
            "compact keyboard missing\n{screen}"
        );
        let large = render(&mut app, 100, 35);
        assert!(
            large.contains("Keyboard Biofeedback"),
            "full keyboard missing\n{large}"
        );
        app.target = "abcde".chars().collect();
        for ch in "axcde".chars() {
            app.handle_char_input(ch);
        }
        for (width, height) in [(60, 20), (80, 24), (100, 35), (160, 45)] {
            app.mode = Mode::Debrief;
            let screen = render(&mut app, width, height);
            assert!(
                screen.contains("Accuracy 80.0%"),
                "debrief score clipped at {width}x{height}\n{screen}"
            );
            app.mode = Mode::Dashboard;
            for (tab, label) in [
                (DashboardTab::Trends, "Progress trends"),
                (DashboardTab::KeyboardHeatmap, "Key inspector"),
                (DashboardTab::FingerLoad, "Right Pinky"),
                (DashboardTab::LevelComparison, "Code Syntax"),
                (DashboardTab::SessionHistory, "Selected round"),
            ] {
                app.dashboard_tab = tab;
                let screen = render(&mut app, width, height);
                assert!(
                    screen.contains(label),
                    "{tab:?} clipped {label} at {width}x{height}\n{screen}"
                );
                if tab == DashboardTab::SessionHistory {
                    assert!(
                        screen.contains("Raw"),
                        "history details clipped at {width}x{height}\n{screen}"
                    );
                }
                if tab == DashboardTab::KeyboardHeatmap {
                    assert!(
                        screen.contains("Errors"),
                        "key inspector clipped at {width}x{height}\n{screen}"
                    );
                }
            }
        }
    }

    #[test]
    fn resize_message_and_long_tokens() {
        let mut app = App::new_test();
        assert!(render(&mut app, 40, 10).contains("Resize"));
        let text = "a".repeat(300).chars().collect::<Vec<_>>();
        let ranges = target_rows(&text, 20);
        assert_eq!(ranges.len(), 15);
        assert!(ranges.iter().all(|r| r.len() == 20));
    }
}
