//! The install script under a pty, and its output as lines.

use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use crossterm::event::{KeyCode, KeyModifiers};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

pub struct Plan {
    pub shell_only: bool,
    pub niri: bool,
    pub sddm: bool,
    pub login_niri: bool,
    pub optional: bool,
}

pub struct Run {
    master: Box<dyn MasterPty + Send>,
    writer: Mutex<Box<dyn Write + Send>>,
    lines: Arc<Mutex<LineBuf>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    exit: Mutex<Option<i32>>,
}

pub fn start_script(script: &Path, plan: &Plan, cols: u16, rows: u16) -> io::Result<Run> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: rows.max(1),
            cols: cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|err| io::Error::other(err.to_string()))?;
    let mut cmd = CommandBuilder::new("sh");
    cmd.arg(script);
    cmd.arg("--yes");
    if plan.shell_only {
        cmd.arg("--shell-only");
    }
    if plan.niri {
        cmd.arg("--niri");
    } else {
        cmd.arg("--no-niri");
    }
    if plan.sddm {
        cmd.arg("--sddm");
        cmd.arg("--sddm-greeter");
        cmd.arg(if plan.login_niri { "niri" } else { "keep" });
    }
    if plan.optional {
        cmd.arg("--optional");
    }
    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|err| io::Error::other(err.to_string()))?;
    drop(pair.slave);
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|err| io::Error::other(err.to_string()))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|err| io::Error::other(err.to_string()))?;
    let lines = Arc::new(Mutex::new(LineBuf::default()));
    let sink = Arc::clone(&lines);
    thread::spawn(move || read_pty(reader, sink));
    Ok(Run {
        master: pair.master,
        writer: Mutex::new(writer),
        lines,
        child: Mutex::new(child),
        exit: Mutex::new(None),
    })
}

impl Run {
    pub fn finished(&self) -> bool {
        if self
            .exit
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_some()
        {
            return true;
        }
        let mut child = self
            .child
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        match child.try_wait() {
            Ok(Some(status)) => {
                let code = i32::try_from(status.exit_code()).unwrap_or(1);
                *self
                    .exit
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = Some(code);
                true
            }
            _ => false,
        }
    }

    pub fn exit_code(&self) -> Option<i32> {
        *self
            .exit
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    pub fn forward(&self, code: KeyCode, modifiers: KeyModifiers) {
        let bytes = key_bytes(code, modifiers);
        if bytes.is_empty() {
            return;
        }
        let mut writer = self
            .writer
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let _ = writer.write_all(&bytes);
        let _ = writer.flush();
    }

    /// The script's output, unwrapped.
    pub fn output_lines(&self) -> Vec<String> {
        self.lines
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .tail(usize::MAX)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let mut child = self
            .child
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn read_pty(mut reader: Box<dyn Read + Send>, lines: Arc<Mutex<LineBuf>>) {
    let mut buf = [0u8; 4096];
    let mut pending = Vec::new();
    let mut stripper = AnsiStripper::default();
    let push_text = |text: &str, stripper: &mut AnsiStripper| {
        let clean = stripper.push(text);
        if !clean.is_empty()
            && let Ok(mut lines) = lines.lock()
        {
            lines.push(&clean);
        }
    };
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                pending.extend_from_slice(&buf[..n]);
                loop {
                    match std::str::from_utf8(&pending) {
                        Ok(valid) => {
                            push_text(valid, &mut stripper);
                            pending.clear();
                            break;
                        }
                        Err(err) => {
                            let valid_up_to = err.valid_up_to();
                            if valid_up_to > 0 {
                                let valid = std::str::from_utf8(&pending[..valid_up_to])
                                    .unwrap_or_default();
                                push_text(valid, &mut stripper);
                            }
                            if let Some(bad_len) = err.error_len() {
                                push_text("\u{FFFD}", &mut stripper);
                                pending.drain(..valid_up_to + bad_len);
                            } else {
                                pending.drain(..valid_up_to);
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    if !pending.is_empty() {
        let tail = String::from_utf8_lossy(&pending);
        push_text(&tail, &mut stripper);
    }
}

fn key_bytes(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
    match code {
        KeyCode::Char(ch) if modifiers.contains(KeyModifiers::CONTROL) => {
            if ch.is_ascii_alphabetic() || ch == '@' || matches!(ch, '['..='_') {
                vec![(ch.to_ascii_uppercase() as u8) & 0x1f]
            } else {
                Vec::new()
            }
        }
        KeyCode::Char(ch) => ch.to_string().into_bytes(),
        KeyCode::Enter => vec![b'\r'],
        KeyCode::Tab => vec![b'\t'],
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Esc => vec![0x1b],
        KeyCode::Up => b"\x1b[A".to_vec(),
        KeyCode::Down => b"\x1b[B".to_vec(),
        KeyCode::Right => b"\x1b[C".to_vec(),
        KeyCode::Left => b"\x1b[D".to_vec(),
        _ => Vec::new(),
    }
}

#[derive(Default)]
struct LineBuf {
    done: Vec<String>,
    cur: String,
    /// A `\r` waiting to see if the next byte is `\n`. A pty writes `\r\n`.
    cr: bool,
}

impl LineBuf {
    fn push(&mut self, text: &str) {
        for ch in text.chars() {
            if self.cr {
                self.cr = false;
                if ch == '\n' {
                    self.commit();
                    continue;
                }
                self.cur.clear();
            }
            match ch {
                '\r' => self.cr = true,
                '\n' => self.commit(),
                other if other.is_control() => {}
                other => self.cur.push(other),
            }
        }
        if self.done.len() > 2000 {
            let extra = self.done.len() - 2000;
            self.done.drain(0..extra);
        }
    }

    fn commit(&mut self) {
        self.done.push(std::mem::take(&mut self.cur));
    }

    fn tail(&self, rows: usize) -> Vec<String> {
        let mut all: Vec<String> = self.done.clone();
        if !self.cur.is_empty() {
            all.push(self.cur.clone());
        }
        let rows = rows.max(1);
        if all.len() > rows {
            all.split_off(all.len() - rows)
        } else {
            all
        }
    }
}

#[derive(Default)]
enum AnsiState {
    #[default]
    Normal,
    Esc,
    Csi,
    Osc,
    OscEsc,
}

#[derive(Default)]
struct AnsiStripper {
    state: AnsiState,
}

impl AnsiStripper {
    fn push(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            match self.state {
                AnsiState::Normal => {
                    if ch == '\u{1b}' {
                        self.state = AnsiState::Esc;
                    } else {
                        out.push(ch);
                    }
                }
                AnsiState::Esc => match ch {
                    '[' => self.state = AnsiState::Csi,
                    ']' => self.state = AnsiState::Osc,
                    _ => self.state = AnsiState::Normal,
                },
                AnsiState::Csi => {
                    if ('\u{40}'..='\u{7e}').contains(&ch) {
                        self.state = AnsiState::Normal;
                    }
                }
                AnsiState::Osc => {
                    if ch == '\u{7}' {
                        self.state = AnsiState::Normal;
                    } else if ch == '\u{1b}' {
                        self.state = AnsiState::OscEsc;
                    }
                }
                AnsiState::OscEsc => {
                    if ch == '\\' {
                        self.state = AnsiState::Normal;
                    } else if ch == '\u{1b}' {
                        self.state = AnsiState::OscEsc;
                    } else {
                        self.state = AnsiState::Osc;
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
fn strip_ansi(text: &str) -> String {
    AnsiStripper::default().push(text)
}

#[cfg(test)]
mod tests {
    use super::{AnsiStripper, LineBuf, key_bytes, strip_ansi};
    use crossterm::event::{KeyCode, KeyModifiers};

    #[test]
    fn pty_crlf_keeps_the_line() {
        let mut buf = LineBuf::default();
        buf.push("script-output-line\r\n");
        buf.push("split\r");
        buf.push("\n");
        buf.push("bare\n");
        assert_eq!(
            buf.tail(10),
            vec![
                "script-output-line".to_string(),
                "split".to_string(),
                "bare".to_string(),
            ]
        );
    }

    #[test]
    fn key_bytes_restricts_ctrl_masking() {
        assert_eq!(
            key_bytes(KeyCode::Char('c'), KeyModifiers::CONTROL),
            vec![0x03]
        );
        assert_eq!(
            key_bytes(KeyCode::Char('C'), KeyModifiers::CONTROL),
            vec![0x03]
        );
        assert_eq!(
            key_bytes(KeyCode::Char('@'), KeyModifiers::CONTROL),
            vec![0x00]
        );
        assert_eq!(
            key_bytes(KeyCode::Char('['), KeyModifiers::CONTROL),
            vec![0x1b]
        );
        assert_eq!(
            key_bytes(KeyCode::Char('_'), KeyModifiers::CONTROL),
            vec![0x1f]
        );
        assert!(key_bytes(KeyCode::Char('1'), KeyModifiers::CONTROL).is_empty());
        assert!(key_bytes(KeyCode::Char('é'), KeyModifiers::CONTROL).is_empty());
    }

    #[test]
    fn strip_ansi_handles_csi_final_bytes_and_split_chunks() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m"), "red");
        assert_eq!(strip_ansi("a\x1b[3~b\x1b[1@c"), "abc");
        assert_eq!(strip_ansi("\x1b]0;title\x07ok"), "ok");
        assert_eq!(strip_ansi("\x1b]0;title\x1b\\ok"), "ok");

        let mut stripper = AnsiStripper::default();
        assert_eq!(stripper.push("hello \x1b["), "hello ");
        assert_eq!(stripper.push("31;1mworld"), "world");
    }
}
