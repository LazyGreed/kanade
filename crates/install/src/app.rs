//! The event loop: keys, the stages, and the script once it starts.

use std::io;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::{Backend, ClearType, CrosstermBackend};

use crate::args::parse_args;
use crate::choices::{choice_count, niri_on, toggle};
use crate::scan::{quit_code, scan, stdio_is_tty};
use crate::script::{Plan, Run, start_script};
use crate::terminal::{enter_terminal, restore_terminal};
use crate::ui::{Stage, Ui, body_rows, column_width, draw};

pub fn run() -> i32 {
    let args = parse_args();
    let scan = scan();
    if !stdio_is_tty() {
        for line in &scan.lines {
            eprintln!("{line}");
        }
        for line in &scan.refusal {
            eprintln!("{line}");
        }
        if scan.refusal.is_empty() {
            eprintln!("failed to find a terminal");
        }
        return 1;
    }

    let mut stdout = io::stdout();
    if enter_terminal(&mut stdout).is_err() {
        restore_terminal();
        eprintln!("failed to find a terminal");
        return 1;
    }
    let guard = TermGuard;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = match Terminal::new(backend) {
        Ok(terminal) => terminal,
        Err(err) => {
            drop(guard);
            eprintln!("failed to open the terminal: {err}");
            return 1;
        }
    };
    // `Terminal::clear` asks the terminal for its cursor position first, and one that does not
    // answer aborts the installer. `wipe` has already cleared the screen and the buffers are
    // new, so clear the screen directly.
    if let Err(err) = terminal.backend_mut().clear_region(ClearType::All) {
        drop(terminal);
        drop(guard);
        eprintln!("failed to open the terminal: {err}");
        return 1;
    }
    let _ = terminal.hide_cursor();

    let mut stage = Stage::Scan;
    let mut focus = 0usize;
    let mut shell_only = args.shell_only;
    let mut niri = niri_on(args.shell_only, args.no_niri, args.sddm, args.niri);
    let mut sddm = args.sddm;
    let mut login_niri = args.greeter_niri.unwrap_or(scan.hybrid_nvidia);
    let mut optional = args.optional;
    let mut run_state: Option<Run> = None;

    let outcome = loop {
        if let Some(active) = run_state.as_ref() {
            let _ = active.finished();
        }
        let ui = Ui {
            scan: &scan,
            stage,
            focus,
            shell_only,
            niri,
            sddm,
            login_niri,
            optional,
            run: run_state.as_ref(),
        };
        if let Err(err) = terminal.draw(|frame| draw(frame, &ui)) {
            break Outcome::Fail(format!("failed to draw: {err}"));
        }

        // an error here is not "no event": it would redraw at full speed with a screen that never
        // changes, so it ends the loop and says why, as a failed draw does
        match event::poll(Duration::from_millis(50)) {
            Ok(false) => continue,
            Ok(true) => {}
            Err(err) => break Outcome::Fail(format!("failed to read the terminal: {err}")),
        }
        // a key that could not be read is dropped, as the terminal may still answer the next one
        let Ok(happened) = event::read() else {
            continue;
        };
        if let Event::Resize(cols, rows) = happened {
            if let Some(active) = run_state.as_ref() {
                active.resize(column_width(cols), body_rows(rows));
            }
            let _ = terminal.backend_mut().clear_region(ClearType::All);
            continue;
        }
        let Event::Key(key) = happened else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }

        if let Some(active) = run_state.as_ref() {
            if active.finished() {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => {
                        break Outcome::Code(active.exit_code().unwrap_or(1));
                    }
                    _ => {}
                }
                continue;
            }
            active.forward(key.code, key.modifiers);
            continue;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            break Outcome::Code(quit_code(&scan));
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => break Outcome::Code(quit_code(&scan)),
            KeyCode::Up | KeyCode::BackTab => {
                if stage == Stage::Plan {
                    focus = focus.saturating_sub(1);
                }
            }
            KeyCode::Down | KeyCode::Tab => {
                if stage == Stage::Plan && focus < choice_count(sddm) - 1 {
                    focus += 1;
                }
            }
            KeyCode::Char(' ') => {
                if stage == Stage::Plan {
                    toggle(
                        focus,
                        &mut shell_only,
                        &mut niri,
                        &mut sddm,
                        &mut login_niri,
                        &mut optional,
                    );
                    if focus >= choice_count(sddm) {
                        focus = choice_count(sddm) - 1;
                    }
                }
            }
            KeyCode::Enter => match stage {
                Stage::Scan if scan.refusal.is_empty() => stage = Stage::Plan,
                Stage::Scan => {}
                Stage::Plan => {
                    let (cols, rows) = terminal
                        .size()
                        .map(|size| (size.width, size.height))
                        .unwrap_or((80, 24));
                    match start_script(
                        &args.script,
                        &Plan {
                            shell_only,
                            niri,
                            sddm,
                            login_niri,
                            optional,
                        },
                        column_width(cols),
                        body_rows(rows),
                    ) {
                        Ok(started) => {
                            run_state = Some(started);
                            stage = Stage::Running;
                        }
                        Err(err) => {
                            break Outcome::Fail(format!(
                                "failed to run the install script: {err}"
                            ));
                        }
                    }
                }
                Stage::Running => {}
            },
            _ => {}
        }
    };

    drop(terminal);
    drop(guard);
    match outcome {
        Outcome::Code(code) => code,
        Outcome::Fail(message) => {
            eprintln!("{message}");
            1
        }
    }
}

struct TermGuard;

impl Drop for TermGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

enum Outcome {
    Code(i32),
    Fail(String),
}
