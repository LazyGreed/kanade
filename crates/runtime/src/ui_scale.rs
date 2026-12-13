//! The UI scale: one multiplier on top of each output's own scale (ADR 0091).
//!
//! Views, layouts and drawing work in a virtual space, the compositor's logical pixels divided
//! by it. The runtime multiplies back wherever the compositor is spoken to (surface sizes,
//! margins, regions, the pointer, the caret) and draws at the output's scale times it, so text,
//! icons, bodies, input regions and hit tests all scale together and no view knows. The buffer
//! stays at the output's real scale.
//!
//! A scale may be set for every output at once and for one output by name; a window takes the
//! scale of the output it is on, and a context tied to no output takes the global one.

use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};

use crate::changes;
use crate::unpoisoned::MutexExt;

// the least and the most a scale may be; a caller's own range lies inside it
const LEAST: f32 = 0.5;
const MOST: f32 = 4.0;

// a global scale and the per-output scales over it, whole so a frame never mixes two
#[derive(Clone, Debug, PartialEq)]
struct Scales {
    global: f32,
    outputs: BTreeMap<String, f32>,
}

impl Scales {
    fn new(global: f32) -> Self {
        Self {
            global,
            outputs: BTreeMap::new(),
        }
    }

    // the output's own scale, else the global one
    fn on(&self, output: &str) -> f32 {
        self.outputs.get(output).copied().unwrap_or(self.global)
    }
}

// what was asked, from any thread
static WANTED: LazyLock<Mutex<Scales>> = LazyLock::new(|| Mutex::new(Scales::new(1.0)));

// what the event loop has applied; all drawing and talking to the compositor reads this one, so a
// frame never mixes two scales
static APPLIED: LazyLock<Mutex<Scales>> = LazyLock::new(|| Mutex::new(Scales::new(1.0)));

// a scale in the range the runtime can draw at; none for one it cannot
fn sane(scale: f32) -> Option<f32> {
    (LEAST..=MOST).contains(&scale).then_some(scale)
}

/// The scale the shell is shown at now, 1.0 unless set. The virtual space's `monitor.width` times
/// it is the output's logical width, which is what niri's own sizes are in.
pub fn ui_scale() -> f32 {
    APPLIED.locked().global
}

/// The scale in effect on one output: its own if one was set, else `ui_scale`.
pub fn ui_scale_on(output: &str) -> f32 {
    APPLIED.locked().on(output)
}

/// Asks for a scale for every output, from any thread, and draws every window again at it. Before
/// the runtime starts it is the scale the first window opens at. A value outside `LEAST` to `MOST`,
/// or not a number, is ignored.
pub fn set_ui_scale(scale: f32) {
    set_ui_scales(scale, std::iter::empty());
}

/// Asks for a global scale and one per output, replacing every earlier per-output scale, from any
/// thread. An output not named takes the global one.
pub fn set_ui_scales<I>(scale: f32, outputs: I)
where
    I: IntoIterator<Item = (String, f32)>,
{
    let Some(scale) = sane(scale) else {
        return;
    };

    let mut wanted = Scales::new(scale);
    for (output, scale) in outputs {
        if let Some(scale) = sane(scale) {
            wanted.outputs.insert(output, scale);
        }
    }

    let mut current = WANTED.locked();
    if *current == wanted {
        return;
    }

    *current = wanted;
    drop(current);

    changes::mark_all();
}

// the event loop takes what was asked; whether it differs from what was applied
pub(crate) fn adopt() -> bool {
    let wanted = WANTED.locked().clone();
    let mut applied = APPLIED.locked();

    if *applied == wanted {
        return false;
    }

    *applied = wanted;

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_without_its_own_scale_takes_the_global_one() {
        let mut scales = Scales::new(1.25);
        assert_eq!(scales.on("eDP-1"), 1.25);

        scales.outputs.insert(String::from("eDP-1"), 0.8);
        assert_eq!(scales.on("eDP-1"), 0.8);
        assert_eq!(scales.on("HDMI-A-1"), 1.25);
    }

    #[test]
    fn a_scale_outside_the_range_is_ignored() {
        assert_eq!(sane(0.4), None);
        assert_eq!(sane(4.1), None);
        assert_eq!(sane(f32::NAN), None);
        assert_eq!(sane(0.8), Some(0.8));
        assert_eq!(sane(2.0), Some(2.0));
    }
}
