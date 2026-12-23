mod app;
mod drills;
mod engine;
mod finger;
mod generator;
mod paragraphs;
mod persistence;
mod theme;
mod ui;

use std::io;
use std::time::Duration;

use crossterm::{
    cursor::Show,
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};

use app::{App, DashboardTab, Mode};

const POLL_TIMEOUT: Duration = Duration::from_millis(100);

/// Restores the terminal on normal exit, setup failures, I/O errors and unwinding.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, Show);
    }
}

fn main() -> io::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!("yubi {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("--help" | "-h") => {
            println!("Yubi — terminal typing trainer\nUsage: yubi [--help | --version]\nEnter starts practice; d opens history; Esc returns to Setup.");
            return Ok(());
        }
        Some(arg) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Unknown argument {arg}. Run yubi --help."),
            ))
        }
        None => {}
    }
    let app = App::new();
    enable_raw_mode()?;
    let guard = TerminalGuard;
    execute!(io::stdout(), EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let result = run_app(&mut terminal, app);
    drop(terminal);
    drop(guard);
    result
}

fn run_app(terminal: &mut Terminal<CrosstermBackend<io::Stdout>>, mut app: App) -> io::Result<()> {
    let mut quit_after_save_failure = false;
    loop {
        app.tick();
        terminal.draw(|frame| ui::draw(frame, &mut app))?;
        // Only animated practice rounds need a periodic redraw. Static views
        // sleep until input or resize, even with a large history.
        let event = if app.mode == Mode::Typing {
            if event::poll(POLL_TIMEOUT)? {
                Some(event::read()?)
            } else {
                None
            }
        } else {
            Some(event::read()?)
        };
        if let Some(Event::Key(key)) = event {
            let before = app.mode;
            app.tick();
            if before == Mode::Typing && app.mode != Mode::Typing {
                continue;
            }
            if key.kind != KeyEventKind::Release {
                handle_key(&mut app, key);
            }
        }
        if app.history_error.is_none() {
            quit_after_save_failure = false;
        }
        if app.should_quit {
            app.save_pending();
            if let Some(error) = &app.history_error {
                if quit_after_save_failure {
                    return Err(io::Error::other(error.clone()));
                }
                quit_after_save_failure = true;
                app.should_quit = false;
                app.mode = Mode::Setup;
                app.history_error =
                    Some(format!("Unsaved rounds. [s] Retry, or quit again. {error}"));
                continue;
            }
            break;
        }
    }
    Ok(())
}

fn handle_key(app: &mut App, key: KeyEvent) {
    if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c' | 'q'))
    {
        app.should_quit = true;
        return;
    }
    if key.code == KeyCode::F(2) {
        app.cycle_theme();
        return;
    }
    match app.mode {
        Mode::Consent => match key.code {
            KeyCode::Esc => app.should_quit = true,
            KeyCode::Char('y') | KeyCode::Char('Y') => app.set_tracking_consent(true),
            KeyCode::Char('n') | KeyCode::Char('N') => app.set_tracking_consent(false),
            _ => {}
        },
        Mode::Setup => match key.code {
            KeyCode::Esc => app.should_quit = true,
            KeyCode::Down | KeyCode::Tab => app.setup_focus_next(),
            KeyCode::Up | KeyCode::BackTab => app.setup_focus_prev(),
            KeyCode::Left => app.setup_cycle_left(),
            KeyCode::Right => app.setup_cycle_right(),
            KeyCode::Enter => app.start_new_round(),
            KeyCode::Char('d') => app.mode = Mode::Dashboard,
            KeyCode::Char('p') => app.set_tracking_consent(app.track_progress != Some(true)),
            KeyCode::Char('s') => app.save_pending(),
            _ => {}
        },
        Mode::Typing => {
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                match key.code {
                    KeyCode::Char('w') | KeyCode::Backspace => {
                        app.handle_delete_word();
                        return;
                    }
                    KeyCode::Char('r') => {
                        app.restart_current_round();
                        return;
                    }
                    _ => return,
                }
            }
            if key
                .modifiers
                .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
            {
                return;
            }
            match key.code {
                KeyCode::Esc => app.cancel_round(),
                KeyCode::Backspace => app.handle_backspace(),
                KeyCode::Enter => {
                    app.handle_char_input('\n');
                }
                KeyCode::Char(c) => {
                    app.handle_char_input(c);
                }
                _ => {}
            }
        }
        Mode::Debrief => match key.code {
            KeyCode::Char('r') => {
                app.restart_current_round();
                app.mode = Mode::Typing;
            }
            KeyCode::Char('w') => {
                app.practice_domain = crate::app::PracticeDomain::NaturalLanguage;
                app.training_mode = crate::app::TrainingMode::FocusWeakest;
                app.start_new_round();
            }
            KeyCode::Enter => {
                app.start_new_round();
            }
            KeyCode::Tab => {
                app.mode = Mode::Dashboard;
            }
            KeyCode::Esc => {
                app.mode = Mode::Setup;
            }
            KeyCode::Char('q') => app.should_quit = true,
            _ => {}
        },
        Mode::Dashboard => match key.code {
            KeyCode::Char('q') => app.should_quit = true,
            KeyCode::Esc => app.mode = Mode::Setup,
            KeyCode::Char('1') => app.set_dashboard_tab(DashboardTab::Trends),
            KeyCode::Char('2') => app.set_dashboard_tab(DashboardTab::KeyboardHeatmap),
            KeyCode::Char('3') => app.set_dashboard_tab(DashboardTab::FingerLoad),
            KeyCode::Char('4') => app.set_dashboard_tab(DashboardTab::LevelComparison),
            KeyCode::Char('5') => app.set_dashboard_tab(DashboardTab::SessionHistory),
            KeyCode::Tab => app.cycle_dashboard_tab(),
            KeyCode::BackTab => app.prev_dashboard_tab(),
            KeyCode::Char('t') | KeyCode::Char('T') => app.cycle_time_filter(),
            KeyCode::Char('l') | KeyCode::Char('L') => app.cycle_level_filter(),
            KeyCode::Char('m' | 'M') => app.cycle_mode_filter(),
            KeyCode::Char('k' | 'K') => app.cycle_layout_filter(),
            KeyCode::Char('h' | 'H') if app.dashboard_tab == DashboardTab::KeyboardHeatmap => {
                app.cycle_heatmap_mode()
            }
            KeyCode::Char('s') => app.save_pending(),
            KeyCode::Up => match app.dashboard_tab {
                DashboardTab::KeyboardHeatmap => app.move_heatmap_selection(-1, 0),
                DashboardTab::SessionHistory => {
                    let count = app.filtered_sessions().len();
                    app.history_prev(count);
                }
                _ => {}
            },
            KeyCode::Down => match app.dashboard_tab {
                DashboardTab::KeyboardHeatmap => app.move_heatmap_selection(1, 0),
                DashboardTab::SessionHistory => {
                    let count = app.filtered_sessions().len();
                    app.history_next(count);
                }
                _ => {}
            },
            KeyCode::Left => {
                if app.dashboard_tab == DashboardTab::KeyboardHeatmap {
                    app.move_heatmap_selection(0, -1);
                }
            }
            KeyCode::Right => {
                if app.dashboard_tab == DashboardTab::KeyboardHeatmap {
                    app.move_heatmap_selection(0, 1);
                }
            }
            KeyCode::PageUp => {
                if app.dashboard_tab == DashboardTab::SessionHistory {
                    app.history_page_up(app.history_page_size);
                }
            }
            KeyCode::PageDown => {
                if app.dashboard_tab == DashboardTab::SessionHistory {
                    let count = app.filtered_sessions().len();
                    app.history_page_down(count, app.history_page_size);
                }
            }
            KeyCode::Home => {
                if app.dashboard_tab == DashboardTab::SessionHistory {
                    app.history_first();
                }
            }
            KeyCode::End => {
                if app.dashboard_tab == DashboardTab::SessionHistory {
                    let count = app.filtered_sessions().len();
                    app.history_last(count);
                }
            }
            // Goes back to Setup rather than immediately starting a new
            // round, so the user can change level/training-mode between
            // rounds (or just hit Enter again to keep the same settings).
            KeyCode::Char('r') => app.mode = Mode::Setup,
            _ => {}
        },
    }
}

#[cfg(test)]
mod routing_tests {
    use super::*;
    #[test]
    fn user_navigation_and_control_input() {
        let mut app = App::new_test();
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
        );
        assert_eq!(app.mode, Mode::Dashboard);
        app.dashboard_tab = DashboardTab::KeyboardHeatmap;
        let previous_mode = app.mode_filter;
        let previous_heat = app.heatmap_mode;
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE),
        );
        assert_ne!(previous_mode, app.mode_filter);
        assert_eq!(previous_heat, app.heatmap_mode);
        handle_key(&mut app, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.mode, Mode::Setup);
        handle_key(&mut app, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        handle_key(
            &mut app,
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
        );
        assert!(app.typed.is_empty());
        handle_key(&mut app, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(app.mode, Mode::Setup);
        assert!(!app.should_quit);
        assert!(app.history.sessions.is_empty());
    }
}
