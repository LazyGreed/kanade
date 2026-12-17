//! Explicit edits to the separate workflow file. Only the worker touches disk.
use std::sync::{LazyLock, Mutex};

use kanade_runtime::{MutexExt, worker};

use super::*;
use crate::config::{
    Choices,
    context::{Action, Workflow, WorkflowFile, workflow_path},
};

const VALUES: [&str; 2] = ["automation trigger value", "automation branch value"];
const WEATHER: Choices = Choices::named(crate::config::context::WEATHER);
const BRANCH: Choices = Choices::labeled(&["always", "if"], &[("if", "If…")]);
const EVENTS: Choices = Choices::named(&["workspace", "app", "time", "power", "weather"]);
const WORKSPACE: Choices = Choices::named(&["workspace", "index"]);
const POWER: Choices = Choices::labeled(
    &["battery", "charging"],
    &[("battery", "Discharging"), ("charging", "Plugged in")],
);
const PROFILES: Choices = Choices::named(&["keep", "custom", "studio", "notebook", "glass"]);
const CORNERS: Choices = Choices::named(&["keep", "finish", "rounded", "balanced", "square"]);
const MODES: Choices = Choices::labeled(
    &["keep", "saver", "performance", "adaptive", "dynamic"],
    &[("saver", "Save energy")],
);
const PRIORITIES: Choices = Choices::named(&["low", "normal", "high"]);

struct Editor {
    file: Option<WorkflowFile>,
    busy: bool,
    editing: Option<usize>,
    triggers: [&'static str; 2],
    weather: [&'static str; 2],
    steps: [[&'static str; 3]; 2],
    priority: &'static str,
    message: Option<Result<String, String>>,
    clear_input: bool,
}

static EDITOR: LazyLock<Mutex<Editor>> = LazyLock::new(|| {
    Mutex::new(Editor {
        file: None,
        busy: false,
        editing: None,
        triggers: ["app", "always"],
        weather: ["clear"; 2],
        steps: [["studio", "keep", "keep"], ["keep"; 3]],
        priority: "normal",
        message: None,
        clear_input: false,
    })
});

fn change(edit: impl FnOnce(&mut Editor)) {
    let mut state = EDITOR.locked();
    if state.busy {
        return;
    }
    state.message = None;
    edit(&mut state);
    drop(state);
    drop(Settings::write());
}

fn choose_trigger(slot: usize, kind: &'static str) {
    change(|state| {
        let kind = if kind == "power" { "battery" } else { kind };
        if state.triggers[slot] != kind {
            state.triggers[slot] = kind;
            TextInput::set_text(VALUES[slot], "");
        }
    });
}

impl Editor {
    fn reset_branch(&mut self) {
        self.triggers[1] = "always";
        self.steps[1] = ["keep"; 3];
        for id in VALUES {
            TextInput::set_text(id, "");
        }
    }

    fn set_trigger(&mut self, slot: usize, kind: &'static str, value: &str) {
        self.triggers[slot] = kind;
        if kind == "weather" {
            self.weather[slot] = WEATHER
                .names
                .iter()
                .copied()
                .find(|&key| key == value)
                .unwrap();
        } else {
            TextInput::set_text(VALUES[slot], value);
        }
    }

    fn value(&self, slot: usize) -> String {
        match self.triggers[slot] {
            "charging" => String::new(),
            "weather" => self.weather[slot].into(),
            _ => TextInput::text(VALUES[slot]),
        }
    }

    fn rule(&self) -> std::io::Result<Workflow> {
        let action =
            |slot: usize| Action::parse(self.steps[slot].into_iter().filter(|key| *key != "keep"));
        let rule = Workflow::build(self.triggers[0], &self.value(0), action(0)?, self.priority)?;
        if self.triggers[1] == "always" {
            return Ok(rule);
        }
        let otherwise = (self.steps[1] != ["keep"; 3])
            .then(|| action(1))
            .transpose()?;
        rule.branch(self.triggers[1], &self.value(1), otherwise)
    }
}

fn open_rule(index: Option<usize>) {
    change(|state| {
        state.editing = index;
        state.reset_branch();
        if let Some(rule) = index
            .and_then(|i| state.file.as_ref()?.rules.get(i))
            .cloned()
        {
            let (kind, value, action, priority) = rule.fields();
            state.set_trigger(0, kind, &value);
            state.steps[0] = action.steps();
            state.priority = priority;
            if let Some((kind, value, otherwise)) = rule.branch_fields() {
                state.set_trigger(1, kind, &value);
                state.steps[1] = otherwise.unwrap_or_default().steps();
            }
        }
    });
}

fn submit(remove: bool) {
    change(|state| {
        let Some(file) = state.file.clone() else {
            return;
        };
        let replacement = if remove {
            None
        } else {
            match state.rule() {
                Ok(rule) => Some(rule),
                Err(error) => {
                    state.message = Some(Err(error.to_string()));
                    return;
                }
            }
        };
        let index = state.editing;
        start(
            state,
            move |path| file.save(path, index, replacement),
            if remove { "Rule removed" } else { "Rule saved" },
        );
    });
}

fn load(state: &mut Editor) {
    start(state, WorkflowFile::load, "Rules loaded");
}

fn start(
    state: &mut Editor,
    work: impl FnOnce(&std::path::Path) -> std::io::Result<WorkflowFile> + Send + 'static,
    success: &'static str,
) {
    state.busy = true;
    worker::run(move || {
        let result = workflow_path()
            .ok_or_else(|| std::io::Error::other("No configuration directory"))
            .and_then(|path| work(&path));
        let mut state = EDITOR.locked();
        state.busy = false;
        state.message = Some(match result {
            Ok(file) => {
                state.file = Some(file);
                state.editing = None;
                state.clear_input = true;
                Ok(success.into())
            }
            Err(error) => Err(error.to_string()),
        });
        drop(state);
        drop(Settings::write());
    });
}

fn summary(rule: &Workflow) -> String {
    let (kind, value, action, priority) = rule.fields();
    let describe = |kind: &str, value: &str| match kind {
        "weather" => format!("Weather: {value}"),
        "battery" => format!("Discharging at {value}% or below"),
        "charging" => "Plugged in".into(),
        "index" => format!("Workspace #{value}"),
        "workspace" => format!("Workspace {value}"),
        "app" => format!("Focused app {value}"),
        _ => format!("Local time {value}"),
    };
    let steps = |action: Action| {
        action
            .steps()
            .into_iter()
            .filter(|key| *key != "keep")
            .map(|key| humanize(&MODES, key))
            .collect::<Vec<_>>()
            .join(" → ")
    };
    let mut label = describe(kind, &value);
    if let Some((kind, value, otherwise)) = rule.branch_fields() {
        label.push_str(&format!(
            " · If {} → {} · Else {}",
            describe(kind, &value),
            steps(action),
            otherwise.map_or_else(|| "skip rule".into(), steps)
        ));
    } else {
        label.push_str(&format!(" → {}", steps(action)));
    }
    format!("{label} ({priority} priority)")
}

pub(super) fn rows(settings: &Settings, roles: &Palette) -> Vec<Box<dyn Widget>> {
    let mut state = EDITOR.locked();
    if std::mem::take(&mut state.clear_input) {
        state.reset_branch();
    }
    let mut items: Vec<Box<dyn Widget>> = vec![Box::new(section_heading("Automation", roles))];
    if state.file.is_none() && !state.busy && state.message.is_none() {
        load(&mut state);
    }
    if state.busy {
        items.push(readonly("Updating rules…".into(), roles));
    } else {
        if let Some(message) = &state.message {
            match message {
                Ok(text) => items.push(readonly(text.clone(), roles)),
                Err(error) => items.push(Box::new(notice(error, roles.warning))),
            }
        }
        if let Some(file) = &state.file {
            items.push(readonly("Focus and context rules come first. The highest priority match below wins. Ties go to the first rule.".into(), roles));
            for (i, rule) in file.rules.iter().enumerate() {
                items.push(Box::new(flow(
                    vec![
                        text_button(
                            format!("automation edit {i}"),
                            "edit automation rule",
                            &format!("Edit {}", i + 1),
                            settings,
                            roles,
                            move || open_rule(Some(i)),
                        ),
                        readonly(summary(rule), roles),
                    ],
                    content(),
                    8.0,
                )));
            }
            let title = state
                .editing
                .map_or_else(|| "New rule".into(), |i| format!("Edit rule {}", i + 1));
            items.push(Box::new(
                Text::new(title)
                    .size(theme::text::BODY)
                    .weight(theme::text::SEMIBOLD)
                    .color(roles.ink),
            ));
            for (slot, id) in VALUES.into_iter().enumerate() {
                let kind = state.triggers[slot];
                if slot == 1 {
                    items.push(segmented(
                        "automation branch".into(),
                        &BRANCH,
                        if kind == "always" { "always" } else { "if" },
                        settings,
                        roles,
                        true,
                        |key| {
                            change(|s| {
                                if key == "always" {
                                    s.triggers[1] = "always";
                                    s.steps[1] = ["keep"; 3];
                                    TextInput::set_text(VALUES[1], "");
                                } else if s.triggers[1] == "always" {
                                    s.triggers[1] = "time";
                                }
                            })
                        },
                    ));
                    if kind == "always" {
                        break;
                    }
                } else {
                    items.push(readonly("When".into(), roles));
                }
                let event = match kind {
                    "battery" | "charging" => "power",
                    "index" => "workspace",
                    _ => kind,
                };
                items.push(segmented(
                    format!("automation event {slot}"),
                    &EVENTS,
                    event,
                    settings,
                    roles,
                    true,
                    move |key| choose_trigger(slot, key),
                ));
                if matches!(event, "workspace" | "power") {
                    items.push(segmented(
                        format!("automation condition {slot}"),
                        if event == "power" { &POWER } else { &WORKSPACE },
                        kind,
                        settings,
                        roles,
                        true,
                        move |key| choose_trigger(slot, key),
                    ));
                }
                if kind == "weather" {
                    items.push(segmented(
                        format!("automation weather {slot}"),
                        &WEATHER,
                        state.weather[slot],
                        settings,
                        roles,
                        true,
                        move |key| change(|s| s.weather[slot] = key),
                    ));
                    items.push(readonly(
                        "Requires a current forecast from Weather.".into(),
                        roles,
                    ));
                }
                let hint = match kind {
                    "battery" => "At or below (%) · 0–100",
                    "workspace" => "Exact workspace name",
                    "index" => "Workspace number · 1 or higher",
                    "time" => "Local time · 22:00-07:00",
                    "app" => "Exact focused app ID",
                    _ => "",
                };
                if !hint.is_empty() {
                    items.push(readonly(hint.into(), roles));
                    items.push(text_field(id, content().min(320.0), hint, roles, |_| {
                        submit(false)
                    }));
                }
            }
            for slot in 0..=usize::from(state.triggers[1] != "always") {
                items.push(readonly(
                    if slot == 0 {
                        "Then"
                    } else {
                        "Else · Keep all to skip this rule"
                    }
                    .into(),
                    roles,
                ));
                for (index, (label, choices)) in [
                    ("Profile", &PROFILES),
                    ("Corners", &CORNERS),
                    ("Power mode", &MODES),
                ]
                .into_iter()
                .enumerate()
                {
                    items.push(readonly(label.into(), roles));
                    items.push(segmented(
                        format!("automation {slot} {label}"),
                        choices,
                        state.steps[slot][index],
                        settings,
                        roles,
                        true,
                        move |key| change(|s| s.steps[slot][index] = key),
                    ));
                }
                let hint = match state.steps[slot][2] {
                    "saver" => "Use solid surfaces and disable shell blur.",
                    "performance" => "Disable shell blur while keeping the selected finish.",
                    "dynamic" => {
                        "Save energy at 20% or below on battery. Otherwise disable blur during fullscreen or casting only."
                    }
                    "adaptive" => {
                        "On battery, disable blur and use solid surfaces at 20% or below. Plug in to restore effects."
                    }
                    _ if slot == 1 => {
                        "Else runs only if the event matches and the condition is false."
                    }
                    _ => "Keep skips a step. Choose at least one action.",
                };
                items.push(readonly(hint.into(), roles));
            }
            items.push(readonly("Priority".into(), roles));
            items.push(segmented(
                "automation priority".into(),
                &PRIORITIES,
                state.priority,
                settings,
                roles,
                true,
                |key| change(|s| s.priority = key),
            ));
            let mut actions = vec![text_button(
                "automation save".into(),
                "save rule",
                "Save rule",
                settings,
                roles,
                || submit(false),
            )];
            if state.editing.is_some() {
                actions.push(text_button(
                    "automation remove".into(),
                    "remove rule",
                    "Remove rule",
                    settings,
                    roles,
                    || submit(true),
                ));
                actions.push(text_button(
                    "automation cancel".into(),
                    "cancel edit",
                    "Cancel",
                    settings,
                    roles,
                    || open_rule(None),
                ));
            }
            items.push(Box::new(flow(actions, content(), 8.0)));
        }
        items.push(text_button(
            "automation reload".into(),
            "reload rules",
            "Reload rules",
            settings,
            roles,
            || change(load),
        ));
    }
    vec![Box::new(Column::new(items).width(content()).gap(10.0))]
}
