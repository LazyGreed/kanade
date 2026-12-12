//! The alternate screen and raw mode, restored however the installer leaves.

use std::io::{self, Write};

use crossterm::cursor::{Hide, Show};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

pub fn enter_terminal(stdout: &mut io::Stdout) -> io::Result<()> {
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen, Hide)?;
    // The curl line can leave OSC 8 open, so its URL stays painted on the cells.
    wipe(stdout)?;
    Ok(())
}

fn wipe(stdout: &mut io::Stdout) -> io::Result<()> {
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let mut buf = Vec::new();
    buf.extend_from_slice(b"\x1b[0m\x1b]8;;\x1b\\");
    buf.extend_from_slice(b"\x1b[2J\x1b[H");
    for row in 1..=rows {
        write!(buf, "\x1b[{row};1H")?;
        buf.extend(std::iter::repeat_n(b' ', cols as usize));
    }
    buf.extend_from_slice(b"\x1b[1;1H");
    stdout.write_all(&buf)?;
    stdout.flush()
}

pub fn restore_terminal() {
    let mut stdout = io::stdout();
    let _ = stdout.write_all(b"\x1b[0m\x1b]8;;\x1b\\");
    let _ = execute!(stdout, Show, LeaveAlternateScreen);
    let _ = disable_raw_mode();
}
