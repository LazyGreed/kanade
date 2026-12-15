//! The niri page's data and its worker: which options of niri's `config.kdl` the page
//! offers, what the file gives for each, and the queue that changes them. A press stages the
//! change in memory and the row shows it as not saved; Save sends every staged change as one
//! `apply`, which the engine validates and writes with one backup, and Discard drops them. The
//! file is not touched until then.
//!
//! The engine (`niri_config`) spawns `niri validate` and waits on it, so no call to it is made on
//! the draw thread: a press posts a job, one worker thread runs it, and the result is written into
//! the `Settings` Service, which redraws the window. A row says Saving... until then.
//!
//! The values come from the engine's `read`, never from a copy of the file, and are read again
//! after every job and, while the page shows, when the file's modification time changes. A staged
//! change is laid over that reading, so a row shows what Save would write.

mod catalog;
#[cfg(test)]
pub(super) use catalog::ITEMS;
mod draw;
mod state;
#[cfg(test)]
mod tests;
mod worker;

use std::time::Duration;

pub use catalog::{Control, Item, Number, item};
pub(crate) use draw::clear_inputs_cache;
pub use draw::{
    apply_rule, change, discard, input, load, rebind, remove_rule, save, sync_inputs, undo,
};
pub use state::{
    Current, Shown, State, drawn_changes, format_number, owner_text, quoted, reset_changes,
};

/// The page's name, as `kanade settings open` takes it.
pub const PAGE: &str = "niri";

/// What the footer says on the page when nothing else needs saying.
pub const STANDING: &str = "";

// how often the file's modification time is looked at while the page shows; niri polls at 500 ms
const POLL: Duration = Duration::from_secs(1);
