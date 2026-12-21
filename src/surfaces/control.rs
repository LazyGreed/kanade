// Shared themed button/chip chrome and lightweight hover/press state for Surfaces.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use kanade_runtime::{Color, Rectangle, request_frame};

use super::Outline;
use crate::theme;

/// Canonical vertical sizes for interactive Surface controls.
pub(super) mod size {
    #[allow(dead_code)]
    pub const CHIP: f32 = crate::theme::space::TARGET; // 24.0
    #[allow(dead_code)]
    pub const PILL: f32 = 28.0;
    pub const CONTROL: f32 = 36.0;
    #[allow(dead_code)]
    pub const PRIMARY: f32 = 44.0;
}

/// Visual role for a secondary or selectable Surface control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    /// Secondary button or unselected chip (e.g. Output, Controls, mixer, list back/pill).
    Secondary,
    /// Selected chip or active toggle pill.
    Selected,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct State {
    hovered: bool,
    held: bool,
}

thread_local! {
    static INTERACTION: RefCell<HashMap<u64, State>> = RefCell::new(HashMap::new());
}

fn hash_id(id: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn clear() {
    INTERACTION.with_borrow_mut(HashMap::clear);
}

pub(super) fn state(id: impl Hash) -> (bool, bool) {
    let key = hash_id(id);
    INTERACTION.with_borrow(|map| {
        let s = map.get(&key).copied().unwrap_or_default();
        (s.hovered, s.held)
    })
}

/// Attaches identity-anchored hover and hold tracking for lightweight visual feedback.
pub(super) fn interact(rect: Rectangle, id: impl Hash) -> Rectangle {
    let key = hash_id(id);
    rect.identity(("surface-control", key))
        .on_hover(move |inside| {
            let changed = INTERACTION.with_borrow_mut(|map| {
                let entry = map.entry(key).or_default();
                let was = entry.hovered;
                entry.hovered = inside;
                if !entry.hovered && !entry.held {
                    map.remove(&key);
                }
                was != inside
            });
            if changed {
                request_frame();
            }
        })
        .on_hold(move |down| {
            let changed = INTERACTION.with_borrow_mut(|map| {
                let entry = map.entry(key).or_default();
                let was = entry.held;
                entry.held = down;
                if !entry.hovered && !entry.held {
                    map.remove(&key);
                }
                was != down
            });
            if changed {
                request_frame();
            }
        })
}

/// Applies alpha-preserving hover/press tint over a translucent Glass/Blur container fill.
fn tinted_fill(base: Color, on_surface: Color, hovered: bool, held: bool) -> Color {
    if held {
        theme::over(theme::faded(on_surface, 0.14), base)
    } else if hovered {
        theme::over(theme::faded(on_surface, 0.08), base)
    } else {
        base
    }
}

/// Styles a button/chip rectangle for the active finish (Paper vs Blur/Mono) and pointer state.
pub(super) fn chrome(
    rect: Rectangle,
    height: f32,
    tone: Tone,
    hovered: bool,
    held: bool,
    ring: bool,
) -> Rectangle {
    let roles = theme::island();
    let paper = theme::paper();
    let rect = rect.radius(theme::panel_radius(height / 2.0));

    let rect = if let Some(p) = paper {
        match tone {
            Tone::Secondary => {
                let rect = if held {
                    rect.fill(theme::mix(p.inset, p.ink, 0.08))
                } else if hovered {
                    rect.fill(p.inset)
                } else {
                    rect
                };
                rect.border(1.0, p.graphite)
            }
            Tone::Selected => {
                let fill = if held {
                    theme::mix(p.inset, p.ink, 0.08)
                } else {
                    p.inset
                };
                rect.fill(fill).border(1.0, roles.primary)
            }
        }
    } else {
        match tone {
            Tone::Secondary => rect.fill(tinted_fill(
                roles.surface_container_high,
                roles.on_surface,
                hovered,
                held,
            )),
            Tone::Selected => {
                let base = if theme::finish() == crate::look::Finish::Mono {
                    roles.primary
                } else {
                    roles.surface_container_high
                };
                rect.fill(tinted_fill(base, roles.on_surface, hovered, held))
            }
        }
    };

    rect.border_if(ring)
}
