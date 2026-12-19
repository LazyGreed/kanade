//! The config: TOML, read at start in layers, each over the
//! ones before it: the defaults, then every `*.toml` in `$XDG_CONFIG_HOME/kanade/` (else
//! `~/.config/kanade/`) in alphabetical order, then `$XDG_STATE_HOME/kanade/settings.toml` (else
//! `~/.local/state/kanade/settings.toml`), the layer the Settings window owns (`crate::settings`),
//! which `kanade module` writes through too.
//! Tables merge key by key; any other value, a list too, replaces the one below. Kanade writes only
//! the settings file, never the config directory.
//!
//! A key the registry marks per output may also be set in `[output."<name>"]`, for the monitor of
//! that name only. An output's value wins over the global one from any layer, as the more
//! specific; output values layer like global ones. `config::on` gives the config in effect on one
//! output, resolved once per config, so a view never builds one while drawing.
//!
//! A file may name the layout it is written in with `schema_version`; without one it is the v0.1
//! layout, version 1. An older file is migrated in memory before it applies.
//!
//! Every key is optional, and each key is registered by the one Module that owns it, as a
//! `Setting`: its kind, default, help and whether it takes a restart are defined there once, and
//! reading, checking, `kanade config defaults` and the wiki's Configuration defaults follow from it. A file that
//! is not TOML is skipped whole; a key that is unknown or a value out of range is skipped alone,
//! keeping what the layers below gave it. Either says so on stderr with file and line, so a typo
//! never stops the shell. A reload while running (`crate::reload`) is stricter: any problem keeps
//! the config in effect whole.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::Duration;

use kanade_runtime::{MutexExt, RwLockExt, service::Service};
use serde::Deserialize;
use toml::Value;
use toml::de::{DeTable, DeValue, ValueDeserializer};

use crate::clock::Hours;
use crate::gesture;
use crate::hooks::{self, Commands};
use crate::idle::schedule::Stages;
use crate::island::geometry::{self, Shape};
use crate::island::motion::{Mode, REDUCED_FADE};
use crate::island::presentation::LauncherStyle;
use crate::island::service::Timings;
use crate::look::{
    Accent, Along, Anchor, Bounce, Corners, DockSize, Edge, Entrance, Finish, GlassTint,
    LockBackdrop, LockMedia, LyricsSource, Magnify, Merge, Placement, Profile, SddmBackground,
    ShellMode, Tone, ToneMode, UiDescribe, Visualizer,
};
use crate::modules;
use crate::sources::accessibility;
use crate::sources::notifications::rules::Rule;
use crate::sources::sound::Sounds;
use crate::sources::weather::Units;
use crate::surfaces::launcher::quicklinks::{self as quicklinks_cfg, Quicklink};
use crate::tiles::{self, Placed};

mod automation;
mod check;
pub(crate) mod context;
mod parse;
mod runtime;
mod settings;
#[cfg(test)]
mod tests;
mod types;

pub use check::*;
pub use parse::*;
pub use runtime::*;
pub use settings::*;
pub use types::*;
