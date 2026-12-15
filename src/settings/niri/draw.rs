//! Draw-thread text input cache and UI action entrypoints for the niri settings page.

use std::cell::RefCell;
use std::collections::HashMap;

use kanade_runtime::TextInput;
use kanade_runtime::service::Service;

use super::super::Settings;
use super::catalog::{Control, ITEMS, Item};
use super::state::State;
use super::worker::{Job, post};

// ---- the draw thread's side ----

thread_local! {
    // the generation the text inputs were last looked at for
    static LOOKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };

    // what each input was last set from: the window, the text the file gave, its row's resets
    static SYNCED: RefCell<HashMap<&'static str, (u64, String, u64)>> =
        RefCell::new(HashMap::new());

    // each option's text input id, made once, as an id lives as long as the input's text
    static INPUTS: RefCell<HashMap<&'static str, &'static str>> = RefCell::new(HashMap::new());
}

/// The id of an option's text input.
pub fn input(item: &Item) -> &'static str {
    INPUTS.with_borrow_mut(|inputs| {
        *inputs
            .entry(item.path)
            .or_insert_with(|| Box::leak(format!("settings niri {}", item.path).into_boxed_str()))
    })
}

pub(crate) fn clear_inputs_cache() {
    LOOKED.set(u64::MAX);
    SYNCED.with_borrow_mut(|synced| *synced = HashMap::new());
}

/// Sets a text input to what the file gives when that is not what it was last set from, or its
/// row had a job or a refusal since: an input being typed in, of a row nothing happened to, is left
/// as it is. On the draw thread, which the inputs live on; the view calls it before it builds them.
pub fn sync_inputs(state: &State) {
    if LOOKED.get() == state.generation {
        return;
    }
    LOOKED.set(state.generation);

    SYNCED.with_borrow_mut(|synced| {
        for item in ITEMS {
            if !matches!(item.control, Control::Number(_) | Control::Text { .. }) {
                continue;
            }

            let reset = state.resets.get(item.path).copied().unwrap_or(0);
            let key = (state.epoch, state.input_text(item), reset);

            if synced.get(item.path) != Some(&key) {
                TextInput::set_text(input(item), &key.1);
                synced.insert(item.path, key);
            }
        }
    });
}

/// Reads the config again, off the draw thread.
pub fn load() {
    post(Job::Read);
}

/// Stages a row's changes, with what the row is: nothing is written, and no backup is taken, until
/// `save`. From a press.
pub fn change(row: &'static str, changes: Vec<(&'static str, Option<String>)>) {
    Settings::write().niri.stage(row, changes);
}

/// Stages a rename of one key binding's chord: nothing is written, and no backup is taken, until
/// `save`. An empty chord, or the one it has, takes the staging back. From a rebind row's Enter.
pub fn rebind(old: String, new: String) {
    Settings::write().niri.stage_rebind(old, new);
}

/// Writes every staged change, then every staged chord rename, through the engine: each write is
/// validated and backed up on its own, and the footer's Undo is the last one.
pub fn save() {
    let flush = {
        let mut settings = Settings::write();
        settings.niri.flush()
    };
    let Some(flush) = flush else {
        return;
    };

    post(Job::Save {
        changes: flush.changes,
        rebinds: flush.rebinds,
    });
}

/// Drops every staged change and reads the file again, so the rows show what it holds.
pub fn discard() {
    Settings::write().niri.discard();
    post(Job::Read);
}

/// Undoes the last change this window made, and no other.
pub fn undo() {
    let mut niri = Settings::write();
    let after = niri.niri.undo_after.clone();

    niri.niri.begin(None);
    drop(niri);
    post(Job::Undo { after });
}

/// Applies a recommended rule from niri's config.kdl.
pub fn apply_rule(id: &'static str) {
    let mut niri = Settings::write();
    niri.niri.begin(Some(id));
    drop(niri);
    post(Job::ApplyRule { id });
}

/// Removes a recommended rule from niri's config.kdl.
pub fn remove_rule(id: &'static str) {
    let mut niri = Settings::write();
    niri.niri.begin(Some(id));
    drop(niri);
    post(Job::RemoveRule { id });
}
