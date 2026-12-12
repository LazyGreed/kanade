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

fn read_pty(mut reader: Box<dyn Read + Send>, lines: Arc<Mutex<LineBuf>>) {
    let mut buf = [0u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let text = String::from_utf8_lossy(&buf[..n]);
                let clean = strip_ansi(&text);
                if let Ok(mut lines) = lines.lock() {
                    lines.push(&clean);
                }
            }
        }
    }
}

fn key_bytes(code: KeyCode, modifiers: KeyModifiers) -> Vec<u8> {
    match code {
        KeyCode::Char(ch) if modifiers.contains(KeyModifiers::CONTROL) => {
            let byte = (ch as u8) & 0x1f;
            if byte == 0 { Vec::new() } else { vec![byte] }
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

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            match chars.peek() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if next.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::LineBuf;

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
}
