use std::collections::HashMap;

use crate::service::Service;

// a screen the compositor shows windows on, handed to views made once per monitor
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub name: String,

    pub width: u32,
    pub height: u32,
}

/// The monitors there are now, kept by the runtime as the compositor adds,
/// changes and removes them, so what depends on all of them can `watch` it.
#[derive(Debug, Default)]
pub struct Monitors {
    all: Vec<Monitor>,
    origins: HashMap<String, (i32, i32)>,
    physical: HashMap<String, (u32, u32)>,
}

impl Monitors {
    pub fn all(&self) -> &[Monitor] {
        &self.all
    }

    pub fn has(&self, name: &str) -> bool {
        self.all.iter().any(|monitor| monitor.name == name)
    }

    pub fn origin(&self, name: &str) -> Option<(i32, i32)> {
        self.origins.get(name).copied()
    }

    /// Physical pixel dimensions for `name`, falling back to virtual size times UI scale.
    pub fn physical_size(&self, name: &str) -> (u32, u32) {
        if let Some(&size) = self.physical.get(name)
            && size.0 > 0
            && size.1 > 0
        {
            return size;
        }
        let Some(monitor) = self.all.iter().find(|monitor| monitor.name == name) else {
            return (0, 0);
        };
        let ui = crate::ui_scale::ui_scale_on(name);
        (
            (monitor.width as f32 * ui).round().max(1.0) as u32,
            (monitor.height as f32 * ui).round().max(1.0) as u32,
        )
    }

    pub fn publish(all: Vec<Monitor>) {
        publish(all);
    }
}

impl Service for Monitors {
    fn new() -> Self {
        Self::default()
    }

    // written only by the runtime's output events
    fn listen() {}
}

// the monitors as they now are; the same again changes nothing
pub(crate) fn publish(all: Vec<Monitor>) {
    publish_with_origins(all, HashMap::new());
}

pub(crate) fn publish_with_origins(all: Vec<Monitor>, origins: HashMap<String, (i32, i32)>) {
    publish_with_layout(all, origins, HashMap::new());
}

pub(crate) fn publish_with_layout(
    all: Vec<Monitor>,
    origins: HashMap<String, (i32, i32)>,
    physical: HashMap<String, (u32, u32)>,
) {
    let mut monitors = Monitors::write();

    if monitors.all == all && monitors.origins == origins && monitors.physical == physical {
        monitors.quiet();
    } else {
        monitors.all = all;
        monitors.origins = origins;
        monitors.physical = physical;
    }
}
