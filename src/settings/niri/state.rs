//! In-memory niri settings state, staging, formatting, and value helpers.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use kanade_runtime::service::Service;

use super::super::Settings;
use super::catalog::{Control, Item};
use super::worker::{Done, Stamp};
use crate::niri_config::{self, Reading};

/// What the file gives for an option, in the form its control shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Current {
    Flag(bool),
    Number(f64),
    Text(String),

    /// Nothing is set and niri has no default to show.
    Empty,

    /// A value the control cannot show, as the file has it.
    Foreign(String),
}

/// An option as its row shows it.
pub struct Shown {
    pub current: Current,

    /// Whether the control acts: the config can be edited and no include owns the option.
    pub editable: bool,

    /// Who owns it, if an include does: "Set by appearance.sync".
    pub owner: Option<String>,

    /// Whether the config itself sets it, so Reset has something to remove.
    pub set: bool,

    /// Whether nothing sets it, so niri's default applies.
    pub default: bool,

    /// Whether a change to it waits for the worker.
    pub busy: bool,

    /// Whether a change to it is staged, waiting for Save.
    pub pending: bool,

    /// Whether that change is on its way to the file.
    pub writing: bool,

    /// Why its last change was refused.
    pub refused: Option<String>,
}

// an option of one row, changed and not written yet
#[derive(Clone, PartialEq)]
pub(super) struct Staged {
    pub(super) row: &'static str,
    pub(super) changes: Vec<(&'static str, Option<String>)>,
}

// everything a Save writes: the staged settings, and the staged chord renames
pub(super) struct Flushed {
    pub(super) changes: Vec<(&'static str, Option<String>)>,
    pub(super) rebinds: Vec<(String, String)>,
}

/// What the page knows of the config, kept in the `Settings` Service.
#[derive(Default)]
pub struct State {
    // whether the config has been read since the window opened
    pub loaded: bool,

    // the engine's reading of each path
    pub(super) values: HashMap<&'static str, Reading>,

    // status of recommended installation rules
    pub rules: Vec<niri_config::RuleInfo>,

    // why the config cannot be changed, though it can be read
    pub not_editable: Option<String>,

    // why it cannot be read
    pub unreadable: Option<String>,

    // rows with a change waiting, once for each
    pub(super) busy: Vec<&'static str>,

    // the changes staged since the last Save or Discard, in the order their rows were changed
    pub(super) staged: Vec<Staged>,

    // the key bindings of the config itself, as the worker last read them
    pub(super) bindings: Vec<niri_config::Binding>,

    // the chord renames staged since the last Save or Discard: the chord as the file writes it,
    // and the one asked for
    pub(super) staged_rebinds: Vec<(String, String)>,

    // the rebind rows a Save has posted, which its success takes out of `staged_rebinds`
    pub(super) in_flight_rebinds: Vec<(String, String)>,

    // what those changes would leave in the file, which the rows show in its place
    pub(super) staged_values: HashMap<&'static str, Reading>,

    // whether a Save waits for the worker
    pub(super) saving: bool,

    // the staged changes a Save has posted, which its success takes out of `staged`; a change made
    // to one of those rows meanwhile stays
    pub(super) in_flight: Vec<Staged>,

    // what the last Save wrote, as the engine says it
    pub(super) saved: Option<String>,

    // why a row's last change was refused
    pub(super) refused: HashMap<&'static str, String>,

    // the same, or why an Undo was, as the footer says it
    pub footer: Option<String>,

    // whether the last change this window made can be undone
    pub undoable: bool,

    // hash of the file after the last page change, so a later external change cannot be undone here
    pub(super) undo_after: Option<String>,

    // the file as that change left it
    pub(super) undo_stamp: Option<Stamp>,

    // whether the config sets something niri reads only when it starts
    pub restart: bool,

    // whether an Undo waits for the worker
    pub(super) undoing: bool,

    // what became of the reload niri should have made of the last change
    pub(super) reload: Option<(String, bool)>,

    // counts the changes that may need a text input set again, so the draw thread looks (`sync_inputs`)
    pub generation: u64,

    // the options with a bare block in the config itself (`Control::Drawn::bare_on`)
    pub(super) bare: HashSet<&'static str>,

    // counts the windows opened, which set every input again
    pub(super) epoch: u64,

    // counts the jobs and refusals of each row, which set its own input to what the file holds
    pub(super) resets: HashMap<&'static str, u64>,
}

impl State {
    /// How the option stands.
    pub fn shown(&self, item: &Item) -> Shown {
        // the staged state, as the rows show it: a staged Reset must show niri's default again
        // and a staged value must offer Reset
        let readings: Vec<&Reading> = item
            .paths()
            .into_iter()
            .map(|path| self.reading(path))
            .collect();
        let owner = readings.iter().find_map(|reading| match reading {
            Reading::Included(_, file) | Reading::Overridden(_, file) => Some(owner_text(file)),
            _ => None,
        });
        let mut set = readings
            .iter()
            .any(|reading| matches!(reading, Reading::Own(_)));
        let mut default = readings
            .iter()
            .all(|reading| matches!(reading, Reading::Unset));

        // an option a bare block turns on is at niri's default when it shows that, whatever is written
        if let Control::Drawn {
            default_on,
            bare_on: true,
            ..
        } = item.control
        {
            let at_default = self.current(item) == Current::Flag(default_on);

            set &= !at_default;
            default = at_default;
        }
        let editable = self.loaded
            && self.unreadable.is_none()
            && self.not_editable.is_none()
            && owner.is_none();

        Shown {
            current: self.current(item),
            editable,
            owner,
            set,
            default,
            busy: self.busy.contains(&item.path),
            pending: self.staged.iter().any(|staged| staged.row == item.path),
            writing: self.in_flight.iter().any(|staged| staged.row == item.path),
            refused: self.refused.get(item.path).cloned(),
        }
    }

    pub fn editable(&self) -> bool {
        self.loaded && self.unreadable.is_none() && self.not_editable.is_none()
    }

    /// Whether any row has a change waiting for Save.
    pub fn has_staged(&self) -> bool {
        !self.staged.is_empty() || !self.staged_rebinds.is_empty()
    }

    /// The key bindings the page can rename, as the worker last read them.
    pub fn bindings(&self) -> &[niri_config::Binding] {
        &self.bindings
    }

    /// The chord a staged rebind of this one asks for, if one waits for Save.
    pub fn rebind_pending(&self, chord: &str) -> Option<&str> {
        self.staged_rebinds
            .iter()
            .find(|(old, _)| old == chord)
            .map(|(_, new)| new.as_str())
    }

    /// Whether a Save waits for the worker.
    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn is_busy(&self, row: &str) -> bool {
        self.busy.contains(&row)
    }

    pub fn rule_status(&self, id: &str) -> Option<&niri_config::RuleStatus> {
        self.rules.iter().find(|r| r.id == id).map(|r| &r.status)
    }

    pub(super) fn reading(&self, path: &str) -> &Reading {
        self.staged_values
            .get(path)
            .or_else(|| self.values.get(path))
            .unwrap_or(&Reading::Unset)
    }

    /// The text, number or switch a control shows for the option.
    pub fn current(&self, item: &Item) -> Current {
        if !self.loaded || self.unreadable.is_some() {
            return Current::Empty;
        }

        let given = |path| match self.reading(path) {
            Reading::Unset => None,
            Reading::Own(shown) | Reading::Included(shown, _) | Reading::Overridden(shown, _) => {
                Some(shown.as_str())
            }
        };
        let set = |shown: Option<&str>| shown.is_some_and(|shown| shown != "false");

        match &item.control {
            Control::Flag => Current::Flag(set(given(item.path))),
            Control::Drawn {
                on,
                off,
                default_on,
                bare_on,
            } => Current::Flag(if set(given(on)) {
                true
            } else if set(given(off)) {
                false
            } else {
                *default_on || (*bare_on && self.bare.contains(item.path))
            }),
            Control::Number(number) => match given(item.path) {
                None => number.default.map_or(Current::Empty, Current::Number),
                Some(shown) => shown
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .map_or_else(|| Current::Foreign(shown.to_owned()), Current::Number),
            },
            Control::Choice { default, .. } => match given(item.path) {
                None if default.is_empty() => Current::Empty,
                None => Current::Text((*default).to_owned()),
                Some(shown) => {
                    unquote(shown).map_or_else(|| Current::Foreign(shown.to_owned()), Current::Text)
                }
            },
            Control::Text { .. } => match given(item.path) {
                None => Current::Text(String::new()),
                Some(shown) => {
                    unquote(shown).map_or_else(|| Current::Foreign(shown.to_owned()), Current::Text)
                }
            },
        }
    }

    // what an option's text input holds
    pub(super) fn input_text(&self, item: &Item) -> String {
        match (&item.control, self.current(item)) {
            (Control::Number(number), Current::Number(value)) => {
                format_number(value, number.decimals)
            }
            (_, Current::Text(text) | Current::Foreign(text)) => text,
            _ => String::new(),
        }
    }

    /// Records that this window's own change was just written, so the footer's Undo is that change
    /// and no other (`Editor::undo_only`): the hash the change left, and the file as it left it. The
    /// Outputs section's Keep and Reset write through the engine themselves and call this, since the
    /// page's rows are not the only ones that change niri's file.
    pub fn set_undoable(after: Option<String>) {
        let stamp = niri_config::target(None).ok().map(|file| Stamp::of(&file));
        let mut settings = Settings::write();

        settings.niri.undoable = true;
        settings.niri.undo_after = after;
        settings.niri.undo_stamp = stamp;
    }

    /// The footer's words and whether they warn, if the page has any beyond its standing line.
    pub fn status(&self) -> Option<(String, bool)> {
        if let Some(refused) = &self.footer {
            return Some((refused.clone(), true));
        }

        if self.undoing {
            return Some((String::from("Undoing\u{2026}"), false));
        }

        if self.saving || !self.busy.is_empty() {
            return Some((String::from("Saving\u{2026}"), false));
        }

        if self.has_staged() {
            let count = self.staged.len() + self.staged_rebinds.len();
            let changes = if count == 1 { "change" } else { "changes" };

            return Some((format!("{count} unsaved {changes}"), true));
        }

        self.reload
            .clone()
            .or_else(|| self.saved.clone().map(|said| (said, false)))
    }

    /// What became of the reload niri should have made of the last change: `None` when it has not
    /// said, which is no trouble of the page's when no niri is listening.
    pub(super) fn reloaded(&mut self, applied: Option<bool>) {
        self.reload = Some(match applied {
            Some(true) => (String::from("niri reloaded the config"), false),
            Some(false) => (
                String::from("niri rejected the config; it keeps the one it had"),
                true,
            ),
            None => (String::from("niri has not reloaded the config yet"), true),
        });
        self.generation += 1;
    }

    /// Records why a typed value was not sent.
    pub fn refuse(&mut self, row: &'static str, why: String) {
        self.footer = Some(why.clone());
        self.refused.insert(row, why);

        // its input goes back to what the file holds
        *self.resets.entry(row).or_default() += 1;
        self.generation += 1;
    }

    // a job is posted
    pub(super) fn begin(&mut self, row: Option<&'static str>) {
        self.footer = None;
        self.reload = None;
        self.saved = None;

        match row {
            Some(row) => {
                self.busy.push(row);
                self.refused.remove(row);
            }
            None => self.undoing = true,
        }
    }

    // a rebind is kept until Save, as a row's change is
    pub(crate) fn stage_rebind(&mut self, old: String, new: String) {
        self.footer = None;
        self.reload = None;
        self.saved = None;
        self.generation += 1;

        let at = self
            .staged_rebinds
            .iter()
            .position(|(chord, _)| *chord == old);
        let new = new.trim().to_owned();

        // nothing new asked, or the chord it has: the row goes back to what the file holds
        if new.is_empty() || new == old {
            if let Some(at) = at {
                self.staged_rebinds.remove(at);
            }

            return;
        }

        match at {
            Some(at) => self.staged_rebinds[at].1 = new,
            None => self.staged_rebinds.push((old, new)),
        }
    }

    // a row's change is kept until Save, laid over what the file holds
    pub(crate) fn stage(
        &mut self,
        row: &'static str,
        changes: Vec<(&'static str, Option<String>)>,
    ) {
        self.footer = None;
        self.reload = None;
        self.saved = None;
        self.refused.remove(row);

        // a change that would leave every node as the file has it is not a change: toggling a
        // switch back stages nothing, and the row stops saying Not saved. While a Save is in
        // flight the file still has what that Save posted, not what the row shows, so a row the
        // Save is writing keeps its staged change whatever is typed back
        let writing = self.in_flight.iter().any(|flying| flying.row == row);
        let differs = writing
            || changes.iter().any(|(path, value)| {
                let after = match value {
                    Some(value) => Reading::Own(value.clone()),
                    None => Reading::Unset,
                };

                match self.values.get(path) {
                    Some(before) => *before != after,
                    None => !matches!(after, Reading::Unset),
                }
            });
        let at = self.staged.iter().position(|staged| staged.row == row);

        match (differs, at) {
            (false, Some(at)) => {
                self.staged.remove(at);
            }
            (false, None) => {}
            (true, Some(at)) => self.staged[at].changes = changes,
            (true, None) => self.staged.push(Staged { row, changes }),
        }

        self.restage();
        self.generation += 1;
    }

    // what the staged changes leave, which `reading` shows in place of the file's values
    pub(super) fn restage(&mut self) {
        self.staged_values.clear();

        for staged in &self.staged {
            for (path, value) in &staged.changes {
                let reading = match value {
                    Some(value) => Reading::Own(value.clone()),
                    None => Reading::Unset,
                };

                self.staged_values.insert(path, reading);
            }
        }
    }

    // the changes every staged row holds, for the Save that writes them as one; none if nothing is
    // staged or a Save is already on its way, and the rows say Saving... until the result comes back
    pub(super) fn flush(&mut self) -> Option<Flushed> {
        if !self.has_staged() || self.saving {
            return None;
        }

        self.footer = None;
        self.reload = None;
        self.saved = None;
        self.saving = true;
        self.in_flight = self.staged.clone();
        self.in_flight_rebinds = self.staged_rebinds.clone();
        self.generation += 1;

        Some(Flushed {
            changes: self
                .staged
                .iter()
                .flat_map(|staged| staged.changes.iter().cloned())
                .collect(),
            rebinds: self.staged_rebinds.clone(),
        })
    }

    // drops every staged change, and sets the rows' inputs back to what the file holds
    pub(crate) fn discard(&mut self) {
        self.in_flight.clear();
        self.in_flight_rebinds.clear();
        self.take_staged();
        self.footer = None;
        self.reload = None;
        self.saved = None;
        self.generation += 1;
    }

    pub(super) fn take_staged(&mut self) {
        for staged in std::mem::take(&mut self.staged) {
            *self.resets.entry(staged.row).or_default() += 1;
        }

        self.staged_rebinds.clear();
        self.staged_values.clear();
    }

    // a job is done: the reading it ended with, and what became of the change
    pub(super) fn done(&mut self, done: Done) {
        self.loaded = true;
        self.values = done.read.values;
        self.rules = done.read.rules;
        self.not_editable = done.read.not_editable;
        self.unreadable = done.read.unreadable;
        self.bare = done.read.bare;
        self.restart = done.read.restart;
        self.bindings = done.read.bindings;
        self.generation += 1;

        if done.save {
            self.saving = false;
            let flushed = std::mem::take(&mut self.in_flight);
            let rebound = std::mem::take(&mut self.in_flight_rebinds);

            match done.outcome {
                Some(Ok(said)) => {
                    // the file holds what was posted; a row changed while it was written stays
                    // staged, as its change is not in the file
                    for staged in flushed {
                        if let Some(at) = self.staged.iter().position(|waiting| *waiting == staged)
                        {
                            self.staged.remove(at);
                            *self.resets.entry(staged.row).or_default() += 1;
                        }
                    }
                    for rebind in rebound {
                        if let Some(at) = self
                            .staged_rebinds
                            .iter()
                            .position(|waiting| *waiting == rebind)
                        {
                            self.staged_rebinds.remove(at);
                        }
                    }
                    self.restage();

                    if !said.is_empty() {
                        self.saved = Some(if done.written {
                            format!("Saved: {said}")
                        } else {
                            said
                        });
                    }

                    if done.written {
                        self.undoable = true;
                        self.undo_after = done.after;
                        self.undo_stamp = Some(done.stamp);
                    }
                }
                // a Save that failed keeps every staged change, and the file is as it was, unless
                // an earlier change of the same Save was already written. A rename that was
                // written lost its old chord from the file's bindings, so it is no longer staged;
                // the one that failed, and the ones after it, keep theirs and can be tried again
                Some(Err(why)) => {
                    self.footer = Some(why);

                    let bindings = &self.bindings;
                    self.staged_rebinds
                        .retain(|(old, _)| bindings.iter().any(|bind| &bind.chord == old));

                    if done.written {
                        self.undoable = true;
                        self.undo_after = done.after;
                        self.undo_stamp = Some(done.stamp);
                    }
                }
                None => {}
            }

            return;
        }

        if let Some(row) = done.row {
            if let Some(at) = self.busy.iter().position(|&busy| busy == row) {
                self.busy.remove(at);
            }

            *self.resets.entry(row).or_default() += 1;
        }

        match (done.row, done.undo, done.outcome) {
            (Some(row), _, Some(Err(why))) => {
                self.footer = Some(why.clone());
                self.refused.insert(row, why);
            }
            (Some(_), _, Some(Ok(_))) => {
                if done.written {
                    self.undoable = true;
                    self.undo_after = done.after;
                    self.undo_stamp = Some(done.stamp);
                }
            }
            (None, true, outcome) => {
                self.undoing = false;

                // a second Undo would put the change back; the CLI offers the backups. A refused
                // one keeps its button, as the reason may pass
                match outcome {
                    Some(Err(why)) => self.footer = Some(why),
                    _ => {
                        self.undoable = false;
                        self.undo_after = None;
                    }
                }
            }
            // a read shows what the file holds now: a change made after this window's own is not
            // this window's to undo, so its button goes rather than undoing someone else's change
            _ => {
                if self.undoable && Some(done.stamp) != self.undo_stamp {
                    self.undoable = false;
                    self.undo_after = None;
                    self.undo_stamp = None;
                }
            }
        }
    }

    /// The worker died while saving; release every row so the user can try again.
    pub(super) fn panicked(&mut self) {
        let busy = std::mem::take(&mut self.busy);
        for row in busy {
            *self.resets.entry(row).or_default() += 1;
        }
        self.undoing = false;
        self.saving = false;
        self.in_flight.clear();
        self.footer = Some(String::from(
            "The thread editing niri's config stopped unexpectedly; try again",
        ));
        self.generation += 1;
    }

    /// A window opening starts over: nothing refused, nothing staged, nothing to undo, nothing read.
    pub fn reopen(&mut self) {
        self.footer = None;
        self.reload = None;
        self.saved = None;
        self.refused.clear();
        self.undoable = false;
        self.saving = false;
        self.in_flight.clear();
        self.take_staged();
        self.epoch += 1;
        self.generation += 1;
    }
}

/// Who owns an option an included file sets: "Set by appearance.sync", "Set by x.kdl, an include".
pub fn owner_text(file: &Path) -> String {
    if file.file_name().is_some_and(|name| name == "kanade.kdl") {
        String::from("Set by appearance.sync")
    } else {
        format!(
            "Set by {}, an include",
            file.file_name().map_or_else(
                || file.display().to_string(),
                |name| name.to_string_lossy().into_owned()
            )
        )
    }
}

/// A number as it is written to the file and shown: no zeros after the point, no `-0`.
pub fn format_number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text.as_str()
    };

    if text == "-0" {
        String::from("0")
    } else {
        text.to_owned()
    }
}

// the text of a string as the engine shows it: quoted with KDL v1's escapes, or raw (`r#"..."#`)
pub(super) fn unquote(shown: &str) -> Option<String> {
    if let Some(raw) = shown.strip_prefix('r') {
        let hashes = raw.len() - raw.trim_start_matches('#').len();
        let body = raw[hashes..].strip_prefix('"')?;
        let end = format!("\"{}", "#".repeat(hashes));

        return body.strip_suffix(end.as_str()).map(str::to_owned);
    }

    let inner = shown.strip_prefix('"')?.strip_suffix('"')?;
    let mut text = String::new();
    let mut chars = inner.chars();

    while let Some(char) = chars.next() {
        if char != '\\' {
            text.push(char);
            continue;
        }

        text.push(match chars.next()? {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'b' => '\u{8}',
            'f' => '\u{c}',
            '\\' => '\\',
            '"' => '"',
            '/' => '/',
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }

                let mut code = 0u32;
                let mut digits = 0;
                loop {
                    match chars.next()? {
                        '}' if digits > 0 => break,
                        digit if digits < 6 => {
                            code = code * 16 + digit.to_digit(16)?;
                            digits += 1;
                        }
                        _ => return None,
                    }
                }

                char::from_u32(code)?
            }
            _ => return None,
        });
    }

    Some(text)
}

/// The changes that turn an option on or off, in the engine's terms: a node set to `true`, or
/// removed.
pub fn drawn_changes(item: &Item, enable: bool) -> Vec<(&'static str, Option<String>)> {
    let Control::Drawn {
        on,
        off,
        default_on,
        bare_on,
    } = item.control
    else {
        return Vec::new();
    };
    let flag = Some(String::from("true"));

    match (default_on, enable) {
        // an option a bare block turns on is never left to its default: off is written
        _ if bare_on && enable => vec![(on, flag), (off, None)],
        _ if bare_on => vec![(on, None), (off, flag)],
        // back to niri's default: neither node
        (true, true) | (false, false) => vec![(on, None), (off, None)],
        (true, false) => vec![(on, None), (off, flag)],
        (false, true) => vec![(on, flag), (off, None)],
    }
}

/// What Reset sends for an option: its nodes removed, so niri's default applies; an option a bare
/// block turns on is set off instead, as removing leaves it on.
pub fn reset_changes(item: &Item) -> Vec<(&'static str, Option<String>)> {
    match item.control {
        Control::Drawn {
            default_on,
            bare_on: true,
            ..
        } => drawn_changes(item, default_on),
        _ => item.paths().into_iter().map(|path| (path, None)).collect(),
    }
}

/// What a typed value is written as: a name or text, quoted so it stays text.
pub fn quoted(text: &str) -> String {
    format!("\"{text}\"")
}
