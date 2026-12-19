//! Settings' pages: what the window shows, by task, not by the Module owning each key.
//! Every key of the schema shows on exactly one page, and every Module but the core in exactly one
//! group of the Modules page; the tests hold both.

use crate::icon::Icon;
use crate::sources::compositor::Compositor;

pub fn visible_pages(comp: Compositor) -> Vec<&'static Page> {
    pages_for(comp).collect()
}

pub(super) fn pages_for(comp: Compositor) -> impl Iterator<Item = &'static Page> {
    PAGES.iter().filter(move |page| match page.name {
        "niri" => comp == Compositor::Niri,
        "umbriel" => comp == Compositor::Umbriel,
        _ => true,
    })
}

pub fn route_page(page: &'static str, comp: Compositor) -> &'static str {
    if matches!(page, "displays" | "outputs") {
        "displays"
    } else if matches!(page, "compositor" | "niri" | "umbriel") {
        match comp {
            Compositor::Niri => "niri",
            Compositor::Umbriel => "umbriel",
            Compositor::None => PAGES[0].name,
        }
    } else {
        page
    }
}

// a page of the window
pub struct Page {
    // as `kanade settings open` takes it
    pub name: &'static str,
    pub title: &'static str,

    // a line under the title
    pub summary: &'static str,

    // the heading it is listed under down the side
    pub group: &'static str,
    pub icon: Icon,
    pub sections: &'static [Section],
}

// a heading on a page and its rows
pub struct Section {
    pub title: &'static str,
    pub rows: &'static [Row],
}

// a row of a page
#[derive(PartialEq, Eq, Hash)]
pub enum Row {
    // a key, drawn by its Kind
    Key(&'static str),

    // an edge and a side, as a grid of the eight places they make: three on the top and bottom,
    // the middle of each side
    Position {
        edge: &'static str,
        align: &'static str,
    },

    // `kanade doctor`'s checks, run in the shell; it has no key
    Health,

    // what `kanade sddm status` finds and the root commands still to run; it has no key
    Login,

    // an option of niri's own config (`niri`), by its path in `config.kdl`; it has no key
    Niri(&'static str),

    // the connected monitors, a card each, tried live and then kept or reverted (`outputs`)
    Outputs,

    // a recommended layer rule from Installation.md
    NiriRule(&'static str),

    // an option of Umbriel's own config (`umbriel`), by its path in `config.toml`; it has no key
    Umbriel(&'static str),

    // a recommended rule or preset for Umbriel
    UmbrielRule(&'static str),

    // finds the Weather location from a place name or the IP address, and sets `weather.location`
    // and `weather.place`; it has no key of its own, those two keep their own rows
    Place,
}

impl Row {
    pub fn keys(&self) -> Vec<&'static str> {
        match self {
            Row::Key(key) => vec![key],
            Row::Position { edge, align } => vec![edge, align],
            Row::Health
            | Row::Login
            | Row::Niri(_)
            | Row::Outputs
            | Row::NiriRule(_)
            | Row::Umbriel(_)
            | Row::UmbrielRule(_)
            | Row::Place => Vec::new(),
        }
    }
}

// the Modules page's groups, each Module but the core once
pub const MODULE_GROUPS: &[(&str, &[&str])] = &[
    (
        "Desktop",
        &[
            "dock",
            "windows",
            "wallpaper",
            "wallpaper-surface",
            "workspace",
            "desk",
        ],
    ),
    (
        "Activities",
        &[
            "media",
            "timer",
            "screen-time",
            "live",
            "launcher-entry",
            "battery",
        ],
    ),
    (
        "Notifications & privacy",
        &[
            "notifications",
            "banners",
            "notification-surface",
            "privacy",
            "osd",
            "capture",
            "dictation",
        ],
    ),
    (
        "Controls",
        &[
            "controls",
            "audio",
            "brightness",
            "network",
            "bluetooth",
            "power",
            "tray",
            "launcher",
            "caffeine",
            "night-light",
            "focus",
            "clipboard",
            "clipboard-surface",
            "files-surface",
            "keys-surface",
            "timer-surface",
            "capture-surface",
            "window-surface",
            "strip-surface",
            "emoji-surface",
            "gesture",
        ],
    ),
    (
        "Calendar & weather",
        &[
            "calendar",
            "calendar-surface",
            "calendar-reminders",
            "google-calendar",
            "calendar-subscriptions",
            "weather",
            "weather-surface",
        ],
    ),
    (
        "Session",
        &[
            "lock", "sddm", "idle", "session", "polkit", "settings", "ui", "hooks",
        ],
    ),
];

pub const MODULES: &str = "modules";

// settings owned by another control surface, or lists of tables set in config files only, but
// still accepted in the config schema
pub const EXTERNAL_KEYS: &[&str] = &[
    "dock.pinned",
    // set in a config file, or by dragging a face's handle, not by a click
    "desk.place",
    "gestures",
    "launcher.quicklinks",
    "focus.auto",
    // what an agent may read of the windows: set in a config file or `kanade config set`, not by a click
    "ui.describe",
    "hooks.lock",
    "hooks.unlock",
    "hooks.wallpaper",
    "hooks.tone",
    "hooks.charger",
    "hooks.suspend",
    "hooks.resume",
    "hooks.started",
    "hooks.dnd",
    "hooks.power_profile",
    "hooks.logout",
    "hooks.reboot",
    "hooks.poweroff",
    "hooks.timeout",
];

// old config keys that remain readable but no longer affect the shell
pub const LEGACY_KEYS: &[&str] = &["theme.palette"];

pub const PAGES: &[Page] = &[
    Page {
        name: "appearance",
        title: "Appearance",
        summary: "Choose a profile, schedule light and dark mode, or set your own colors and corners.",
        group: "Everyday",
        icon: Icon::Palette,
        sections: &[
            Section {
                title: "Tone and schedule",
                rows: &[
                    Row::Key("appearance.tone"),
                    Row::Key("appearance.tone_mode"),
                    Row::Key("appearance.light_at"),
                    Row::Key("appearance.dark_at"),
                    Row::Key("appearance.profile_mode"),
                    Row::Key("appearance.day_profile"),
                    Row::Key("appearance.night_profile"),
                ],
            },
            Section {
                title: "Shell",
                rows: &[
                    Row::Key("appearance.profile"),
                    Row::Key("appearance.finish"),
                    Row::Key("appearance.glass_tint"),
                    Row::Key("appearance.shape"),
                    Row::Key("appearance.radius"),
                    Row::Key("appearance.opacity"),
                    Row::Key("appearance.blur_enabled"),
                    Row::Key("appearance.accent"),
                    Row::Key("appearance.custom_accent"),
                ],
            },
            Section {
                title: "Surface and effects",
                rows: &[
                    Row::Key("appearance.surface"),
                    Row::Key("appearance.foreground"),
                    Row::Key("appearance.gradient_end"),
                    Row::Key("appearance.gradient_angle"),
                    Row::Key("appearance.noise"),
                    Row::Key("appearance.ambient"),
                ],
            },
            Section {
                title: "Desktop",
                rows: &[
                    Row::Key("appearance.sync"),
                    Row::Key("appearance.app_overrides"),
                    Row::Key("appearance.icon_theme"),
                    Row::Key("appearance.cursor_theme"),
                ],
            },
            Section {
                title: "Type and size",
                rows: &[
                    Row::Key("appearance.font"),
                    Row::Key("appearance.scale"),
                    Row::Key("appearance.spacing"),
                ],
            },
        ],
    },
    Page {
        name: "displays",
        title: "Displays",
        summary: "Arrange monitors and adjust resolution, scale and orientation.",
        group: "Everyday",
        icon: Icon::Capture,
        sections: &[Section {
            title: "Monitors",
            rows: &[Row::Outputs],
        }],
    },
    Page {
        name: "notifications",
        title: "Notifications & privacy",
        summary: "Choose notification sounds, banner styles and privacy indicators.",
        group: "Everyday",
        icon: Icon::Bell,
        sections: &[
            Section {
                title: "Banners",
                rows: &[Row::Key("banners.entrance")],
            },
            Section {
                title: "Sound",
                rows: &[
                    Row::Key("notifications.sound"),
                    Row::Key("notifications.sound_file"),
                    Row::Key("notifications.sound_volume"),
                    Row::Key("notifications.sound_low"),
                    Row::Key("notifications.sound_normal"),
                    Row::Key("notifications.sound_critical"),
                ],
            },
            Section {
                title: "Rules",
                rows: &[Row::Key("notifications.rules")],
            },
            Section {
                title: "Quiet",
                rows: &[Row::Key("notifications.fullscreen_silence")],
            },
            Section {
                title: "Privacy",
                rows: &[
                    Row::Key("privacy.indicators"),
                    Row::Key("clipboard.exclude"),
                ],
            },
            Section {
                title: "Dictation",
                rows: &[Row::Key("dictate.insert"), Row::Key("dictate.never_in")],
            },
            Section {
                title: "Screenshots",
                rows: &[Row::Key("capture.annotate")],
            },
            Section {
                title: "Screen recording",
                rows: &[
                    Row::Key("recording.quality"),
                    Row::Key("recording.encoder"),
                    Row::Key("recording.device"),
                ],
            },
            Section {
                title: "Live Activities",
                rows: &[Row::Key("live.stale")],
            },
        ],
    },
    Page {
        name: "power",
        title: "Power & night light",
        summary: "Set battery alerts, choose how to control brightness and schedule night light.",
        group: "Everyday",
        icon: Icon::Sunset,
        sections: &[
            Section {
                title: "Battery",
                rows: &[
                    Row::Key("battery.low"),
                    Row::Key("battery.critical"),
                    Row::Key("battery.critical_action"),
                ],
            },
            Section {
                title: "Brightness",
                rows: &[Row::Key("brightness.backend")],
            },
            Section {
                title: "Night light",
                rows: &[
                    Row::Key("night-light.mode"),
                    Row::Key("night-light.temperature"),
                    Row::Key("night-light.sunset"),
                    Row::Key("night-light.sunrise"),
                ],
            },
            Section {
                title: "Controls",
                rows: &[Row::Key("controls.tiles")],
            },
            Section {
                title: "Focus",
                rows: &[
                    Row::Key("focus.dnd"),
                    Row::Key("focus.caffeine"),
                    Row::Key("focus.night_light"),
                ],
            },
        ],
    },
    Page {
        name: "marketplace",
        title: "Marketplace",
        summary: "Browse themes and widgets or manage enabled plugins.",
        group: "Desktop",
        icon: Icon::Folder,
        sections: &[],
    },
    Page {
        name: "automation",
        title: "Automation",
        summary: "Change profiles or performance settings by workspace, app, time or power state.",
        group: "Desktop",
        icon: Icon::Bolt,
        sections: &[],
    },
    Page {
        name: "data",
        title: "Wallpaper, calendar & weather",
        summary: "Choose wallpapers, connect calendars and set your weather location.",
        group: "Desktop",
        icon: Icon::Data,
        sections: &[
            Section {
                title: "Wallpaper",
                rows: &[
                    Row::Key("wallpaper.directory"),
                    Row::Key("wallpaper.density"),
                    Row::Key("wallpaper.collections"),
                    Row::Key("wallpaper.per_monitor"),
                    Row::Key("wallpaper.moving"),
                    Row::Key("wallpaper.parallax"),
                    Row::Key("wallpaper.gradient"),
                    Row::Key("wallpaper.glow"),
                    Row::Key("wallpaper.transition"),
                    Row::Key("wallpaper.transition_duration"),
                ],
            },
            Section {
                title: "Calendar",
                rows: &[
                    Row::Key("calendar.week_start"),
                    Row::Key("calendar.paths"),
                    Row::Key("calendar.reminder"),
                    Row::Key("calendar.subscriptions"),
                    Row::Key("calendar.subscription_interval"),
                ],
            },
            Section {
                title: "Weather",
                rows: &[
                    Row::Place,
                    Row::Key("weather.location"),
                    Row::Key("weather.place"),
                    Row::Key("weather.units"),
                ],
            },
        ],
    },
    Page {
        name: "shell",
        title: "Desktop layout",
        summary: "Show the Island and Dock separately or in one window.",
        group: "Desktop",
        icon: Icon::Sliders,
        sections: &[
            Section {
                title: "Arrangement",
                rows: &[Row::Key("shell.mode")],
            },
            Section {
                title: "Sounds",
                rows: &[Row::Key("shell.interaction_volume")],
            },
            Section {
                title: "Combined position",
                rows: &[Row::Position {
                    edge: "shell.edge",
                    align: "shell.align",
                }],
            },
        ],
    },
    Page {
        name: "island",
        title: "Island",
        summary: "Position the Island in Separate mode and choose what it shows.",
        group: "Desktop",
        icon: Icon::Island,
        sections: &[
            Section {
                title: "Placement",
                rows: &[Row::Position {
                    edge: "island.edge",
                    align: "island.align",
                }],
            },
            Section {
                title: "Activities",
                rows: &[Row::Key("island.layout"), Row::Key("island.priorities")],
            },
            Section {
                title: "Size",
                rows: &[Row::Key("island.width"), Row::Key("island.height")],
            },
            Section {
                title: "Presence",
                rows: &[Row::Key("island.autohide"), Row::Key("island.reserve")],
            },
            Section {
                title: "Pointer",
                rows: &[Row::Key("island.wheel"), Row::Key("island.device_events")],
            },
            Section {
                title: "Bar",
                rows: &[Row::Key("bar.on"), Row::Key("bar.width")],
            },
            Section {
                title: "At Rest",
                rows: &[
                    Row::Key("clock"),
                    Row::Key("rest.clock"),
                    Row::Key("rest.battery"),
                    Row::Key("rest.peek.battery"),
                    Row::Key("rest.peek.weather"),
                    Row::Key("rest.peek.agenda"),
                ],
            },
            Section {
                title: "Playing media",
                rows: &[
                    Row::Key("media.artwork_shape"),
                    Row::Key("media.visualizer"),
                    Row::Key("media.lyrics"),
                ],
            },
            Section {
                title: "Launcher",
                rows: &[
                    Row::Key("launcher.style"),
                    Row::Key("launcher.actions"),
                    Row::Key("launcher.commands"),
                ],
            },
            Section {
                title: "Feedback",
                rows: &[Row::Key("osd.layout")],
            },
            Section {
                title: "Desk",
                rows: &[
                    Row::Key("desk.clock"),
                    Row::Key("desk.clock_corner"),
                    Row::Key("desk.weather"),
                    Row::Key("desk.agenda"),
                    Row::Key("desk.agenda_titles"),
                    Row::Key("desk.media"),
                    Row::Key("desk.media_titles"),
                    Row::Key("desk.notes"),
                    Row::Key("desk.resources"),
                    Row::Key("desk.edit"),
                ],
            },
        ],
    },
    Page {
        name: "dock",
        title: "Dock",
        summary: "Position the Dock in Separate mode and adjust how its icons move.",
        group: "Desktop",
        icon: Icon::Dock,
        sections: &[
            Section {
                title: "Placement",
                rows: &[Row::Position {
                    edge: "dock.edge",
                    align: "dock.align",
                }],
            },
            Section {
                title: "Presence",
                rows: &[Row::Key("dock.autohide"), Row::Key("dock.reserve")],
            },
            Section {
                title: "With the Island",
                rows: &[Row::Key("dock.merge")],
            },
            Section {
                title: "Icons",
                rows: &[Row::Key("dock.size"), Row::Key("dock.magnification")],
            },
            Section {
                title: "Advanced",
                rows: &[Row::Key("windows.apps")],
            },
        ],
    },
    Page {
        name: "motion",
        title: "Motion & timing",
        summary: "Adjust animation speed and how quickly the Island responds.",
        group: "Desktop",
        icon: Icon::Pulse,
        sections: &[
            Section {
                title: "Animation speed",
                rows: &[Row::Key("animation.speed")],
            },
            Section {
                title: "Response",
                rows: &[Row::Key("appearance.motion"), Row::Key("animation.damping")],
            },
            Section {
                title: "Accessibility",
                rows: &[
                    Row::Key("reduced_motion"),
                    Row::Key("appearance.accessibility"),
                ],
            },
            Section {
                title: "Interaction timing",
                rows: &[
                    Row::Key("timings.hover"),
                    Row::Key("timings.expand"),
                    Row::Key("timings.surface_change"),
                    Row::Key("timings.collapse"),
                    Row::Key("timings.grace"),
                    Row::Key("timings.osd"),
                ],
            },
        ],
    },
    Page {
        name: "timer",
        title: "Timer",
        summary: "Set how long you work and rest during each Pomodoro cycle.",
        group: "Focus",
        icon: Icon::Stopwatch,
        sections: &[Section {
            title: "Pomodoro",
            rows: &[
                Row::Key("timer.pomodoro.work"),
                Row::Key("timer.pomodoro.break"),
                Row::Key("timer.pomodoro.long_break"),
                Row::Key("timer.pomodoro.rounds"),
            ],
        }],
    },
    Page {
        name: "screen-time",
        title: "Screen time",
        summary: "Set a daily focus limit and choose whether to save window titles.",
        group: "Focus",
        icon: Icon::Focus,
        sections: &[Section {
            title: "Today",
            rows: &[
                Row::Key("screen-time.limit"),
                Row::Key("screen-time.titles"),
            ],
        }],
    },
    Page {
        name: "lock",
        title: "Lock screen",
        summary: "Preview uses a sample account, wallpaper and player.",
        group: "Sign-in",
        icon: Icon::Lock,
        sections: &[
            Section {
                title: "",
                rows: &[
                    Row::Key("lock.backdrop"),
                    Row::Key("lock.clock_size"),
                    Row::Key("lock.placement"),
                    Row::Key("lock.clock_layout"),
                    Row::Key("lock.widgets"),
                    Row::Key("lock.avatar"),
                    Row::Key("lock.depth"),
                    Row::Key("lock.animated"),
                    Row::Key("lock.spectrum"),
                    Row::Key("lock.media"),
                ],
            },
            Section {
                title: "Unlocking",
                rows: &[Row::Key("lock.pam_service"), Row::Key("lock.grace")],
            },
            Section {
                title: "When idle",
                rows: &[
                    Row::Key("idle.dim"),
                    Row::Key("idle.lock"),
                    Row::Key("idle.screen_off"),
                    Row::Key("idle.suspend"),
                ],
            },
        ],
    },
    Page {
        name: "login",
        title: "Login screen",
        summary: "Choose a theme and background for the SDDM login screen.",
        group: "Sign-in",
        icon: Icon::Keypad,
        sections: &[
            Section {
                title: "",
                rows: &[Row::Key("sddm.theme"), Row::Key("sddm.background")],
            },
            Section {
                title: "Picture",
                rows: &[
                    Row::Key("sddm.background_path"),
                    Row::Key("sddm.surface"),
                    Row::Key("sddm.blur"),
                    Row::Key("sddm.dim"),
                    Row::Key("sddm.sync"),
                ],
            },
            Section {
                title: "Status",
                rows: &[Row::Login],
            },
        ],
    },
    Page {
        name: "niri",
        title: "niri",
        summary: "Edit layout, focus and input settings in niri’s config.kdl. Save to apply your changes.",
        group: "Advanced",
        icon: Icon::Columns,
        sections: &[
            Section {
                title: "Layout",
                rows: &[
                    Row::Niri("layout.gaps"),
                    Row::Niri("layout.center-focused-column"),
                    Row::Niri("layout.always-center-single-column"),
                    Row::Niri("layout.empty-workspace-above-first"),
                    Row::Niri("layout.default-column-display"),
                    Row::Niri("layout.struts.left"),
                    Row::Niri("layout.struts.right"),
                    Row::Niri("layout.struts.top"),
                    Row::Niri("layout.struts.bottom"),
                ],
            },
            Section {
                title: "Focus ring and border",
                rows: &[
                    Row::Niri("layout.focus-ring"),
                    Row::Niri("layout.focus-ring.width"),
                    Row::Niri("layout.focus-ring.active-color"),
                    Row::Niri("layout.focus-ring.inactive-color"),
                    Row::Niri("layout.border"),
                    Row::Niri("layout.border.width"),
                    Row::Niri("layout.border.active-color"),
                    Row::Niri("layout.border.inactive-color"),
                    Row::Niri("layout.shadow"),
                ],
            },
            Section {
                title: "Input",
                rows: &[
                    Row::Niri("input.warp-mouse-to-focus"),
                    Row::Niri("input.focus-follows-mouse"),
                    Row::Niri("input.workspace-auto-back-and-forth"),
                    Row::Niri("input.disable-power-key-handling"),
                    Row::Niri("input.mod-key"),
                ],
            },
            Section {
                title: "Keyboard",
                rows: &[
                    Row::Niri("input.keyboard.repeat-delay"),
                    Row::Niri("input.keyboard.repeat-rate"),
                    Row::Niri("input.keyboard.numlock"),
                    Row::Niri("input.keyboard.track-layout"),
                    Row::Niri("input.keyboard.xkb.layout"),
                    Row::Niri("input.keyboard.xkb.variant"),
                    Row::Niri("input.keyboard.xkb.options"),
                ],
            },
            Section {
                title: "Touchpad",
                rows: &[
                    Row::Niri("input.touchpad.tap"),
                    Row::Niri("input.touchpad.natural-scroll"),
                    Row::Niri("input.touchpad.dwt"),
                    Row::Niri("input.touchpad.left-handed"),
                    Row::Niri("input.touchpad.middle-emulation"),
                    Row::Niri("input.touchpad.accel-speed"),
                    Row::Niri("input.touchpad.accel-profile"),
                    Row::Niri("input.touchpad.scroll-factor"),
                    Row::Niri("input.touchpad.scroll-method"),
                    Row::Niri("input.touchpad.click-method"),
                ],
            },
            Section {
                title: "Mouse",
                rows: &[
                    Row::Niri("input.mouse.natural-scroll"),
                    Row::Niri("input.mouse.left-handed"),
                    Row::Niri("input.mouse.middle-emulation"),
                    Row::Niri("input.mouse.accel-speed"),
                    Row::Niri("input.mouse.accel-profile"),
                    Row::Niri("input.mouse.scroll-factor"),
                    Row::Niri("input.mouse.scroll-method"),
                ],
            },
            Section {
                title: "Cursor",
                rows: &[
                    Row::Niri("cursor.xcursor-theme"),
                    Row::Niri("cursor.xcursor-size"),
                    Row::Niri("cursor.hide-when-typing"),
                    Row::Niri("cursor.hide-after-inactive-ms"),
                ],
            },
            Section {
                title: "Other",
                rows: &[
                    Row::Niri("overview.zoom"),
                    Row::Niri("animations.off"),
                    Row::Niri("animations.slowdown"),
                    Row::Niri("prefer-no-csd"),
                    Row::Niri("screenshot-path"),
                ],
            },
            Section {
                title: "Recommended rules",
                rows: &[
                    Row::NiriRule("blur-xray"),
                    Row::NiriRule("screencast-banners"),
                    Row::NiriRule("overview-backdrop"),
                ],
            },
        ],
    },
    Page {
        name: "umbriel",
        title: "Umbriel",
        summary: "Edit layout, appearance and input settings in Umbriel’s config.toml. Save to apply your changes.",
        group: "Advanced",
        icon: Icon::Columns,
        sections: &[
            Section {
                title: "General & Session",
                rows: &[
                    Row::Umbriel("general.show_cheatsheet"),
                    Row::Umbriel("general.xwayland"),
                    Row::Umbriel("general.xwayland_native_resolution"),
                    Row::Umbriel("general.xwayland_xsettings"),
                    Row::Umbriel("general.xwayland_primary_output"),
                    Row::Umbriel("general.nvidia_sync_workaround"),
                    Row::Umbriel("general.attach_modal_dialogs"),
                    Row::Umbriel("screencast.disable_dynamic_confirmation"),
                    Row::Umbriel("general.autostart"),
                    Row::Umbriel("events.lid_close"),
                    Row::Umbriel("events.lid_open"),
                ],
            },
            Section {
                title: "Effects",
                rows: &[
                    Row::Umbriel("effects.border"),
                    Row::Umbriel("effects.border_unfocused"),
                    Row::Umbriel("effects.cursor"),
                    Row::Umbriel("effects.screen_cast"),
                ],
            },
            Section {
                title: "Layout & Scrolling",
                rows: &[
                    Row::Umbriel("layout.mode"),
                    Row::Umbriel("layout.gap"),
                    Row::Umbriel("layout.extent_presets"),
                    Row::Umbriel("layout.client_maximize"),
                    Row::Umbriel("layout.scrolling.default_extent_fraction"),
                    Row::Umbriel("layout.scrolling.center_focused"),
                    Row::Umbriel("layout.scrolling.center_underfull_strip"),
                    Row::Umbriel("layout.scrolling.center_on_overview_select"),
                    Row::Umbriel("layout.struts.left"),
                    Row::Umbriel("layout.struts.right"),
                    Row::Umbriel("layout.struts.top"),
                    Row::Umbriel("layout.struts.bottom"),
                    Row::Umbriel("layout.stacking.drop_zones"),
                ],
            },
            Section {
                title: "Tabs",
                rows: &[
                    Row::Umbriel("layout.tabs.default_display"),
                    Row::Umbriel("layout.tabs.new_tab_position"),
                    Row::Umbriel("layout.tabs.middle_click_closes"),
                    Row::Umbriel("appearance.tab_bar.visible"),
                    Row::Umbriel("appearance.tab_bar.style"),
                    Row::Umbriel("appearance.tab_bar.height"),
                    Row::Umbriel("appearance.tab_bar.gap"),
                    Row::Umbriel("appearance.tab_bar.font"),
                    Row::Umbriel("appearance.tab_bar.hide_when_single"),
                    Row::Umbriel("appearance.tab_bar.max_tabs"),
                    Row::Umbriel("appearance.tab_bar.overflow"),
                ],
            },
            Section {
                title: "Appearance & Blur",
                rows: &[
                    Row::Umbriel("appearance.prefer_no_csd"),
                    Row::Umbriel("appearance.border_width"),
                    Row::Umbriel("appearance.outer_border_width"),
                    Row::Umbriel("appearance.corner_radius"),
                    Row::Umbriel("appearance.blur.enabled"),
                    Row::Umbriel("appearance.blur.radius"),
                    Row::Umbriel("appearance.blur.passes"),
                    Row::Umbriel("appearance.blur.client_requests"),
                    Row::Umbriel("appearance.blur.noise"),
                    Row::Umbriel("appearance.blur.contrast"),
                    Row::Umbriel("appearance.blur.brightness"),
                    Row::Umbriel("appearance.blur.saturation"),
                    Row::Umbriel("appearance.shadow.enabled"),
                    Row::Umbriel("appearance.shadow.softness"),
                    Row::Umbriel("appearance.shadow.offset_x"),
                    Row::Umbriel("appearance.shadow.offset_y"),
                ],
            },
            Section {
                title: "Title Bar",
                rows: &[
                    Row::Umbriel("appearance.title_bar.mode"),
                    Row::Umbriel("appearance.title_bar.height"),
                    Row::Umbriel("appearance.title_bar.font"),
                    Row::Umbriel("appearance.title_bar.title_align"),
                    Row::Umbriel("appearance.title_bar.button_position"),
                    Row::Umbriel("appearance.title_bar.button_glyph"),
                    Row::Umbriel("appearance.title_bar.button_background"),
                    Row::Umbriel("appearance.title_bar.button_size"),
                    Row::Umbriel("appearance.title_bar.button_gap"),
                    Row::Umbriel("appearance.title_bar.button_padding"),
                    Row::Umbriel("appearance.title_bar.button_corner_radius"),
                ],
            },
            Section {
                title: "Colors",
                rows: &[
                    Row::Umbriel("colors.background"),
                    Row::Umbriel("colors.backdrop"),
                    Row::Umbriel("colors.insert_hint"),
                    Row::Umbriel("colors.border.focused"),
                    Row::Umbriel("colors.border.unfocused"),
                    Row::Umbriel("colors.tab_bar.active"),
                    Row::Umbriel("colors.tab_bar.urgent"),
                ],
            },
            Section {
                title: "Animations",
                rows: &[
                    Row::Umbriel("animation.enabled"),
                    Row::Umbriel("animation.duration_ms"),
                    Row::Umbriel("animation.curve"),
                    Row::Umbriel("animation.windows_opacity.enabled"),
                    Row::Umbriel("animation.windows_minimize.enabled"),
                    Row::Umbriel("animation.windows_minimize.scale"),
                    Row::Umbriel("animation.workspaces.style"),
                    Row::Umbriel("animation.dialogs.dim"),
                    Row::Umbriel("animation.dim_unfocused.dim"),
                ],
            },
            Section {
                title: "Overview & Hot Corners",
                rows: &[
                    Row::Umbriel("overview.titles"),
                    Row::Umbriel("overview.close_buttons"),
                    Row::Umbriel("overview.spread.all_workspaces"),
                    Row::Umbriel("overview.spread.all_outputs"),
                    Row::Umbriel("hot_corners.top_left.enabled"),
                    Row::Umbriel("hot_corners.top_left.delay_ms"),
                    Row::Umbriel("hot_corners.top_left.action"),
                ],
            },
            Section {
                title: "Input & Focus",
                rows: &[
                    Row::Umbriel("input.middle_click_paste"),
                    Row::Umbriel("input.client_window_drag"),
                    Row::Umbriel("input.tiled_edge_resize"),
                    Row::Umbriel("input.x11_input_allow"),
                    Row::Umbriel("input.focus.follows_mouse"),
                    Row::Umbriel("input.focus.hover_raises"),
                    Row::Umbriel("input.focus.hover_raise_delay_ms"),
                    Row::Umbriel("input.focus.refocus_raises"),
                ],
            },
            Section {
                title: "Keyboard",
                rows: &[
                    Row::Umbriel("input.keyboard.layout"),
                    Row::Umbriel("input.keyboard.variant"),
                    Row::Umbriel("input.keyboard.options"),
                    Row::Umbriel("input.keyboard.repeat_delay"),
                    Row::Umbriel("input.keyboard.repeat_rate"),
                    Row::Umbriel("input.keyboard.numlock_toggle"),
                ],
            },
            Section {
                title: "Touchpad",
                rows: &[
                    Row::Umbriel("input.touchpad.tap"),
                    Row::Umbriel("input.touchpad.natural_scroll"),
                    Row::Umbriel("input.touchpad.disable_while_typing"),
                    Row::Umbriel("input.touchpad.drag_lock"),
                    Row::Umbriel("input.touchpad.scroll_method"),
                    Row::Umbriel("input.touchpad.click_method"),
                    Row::Umbriel("input.touchpad.tap_button_map"),
                    Row::Umbriel("input.touchpad.accel_profile"),
                    Row::Umbriel("input.touchpad.sensitivity"),
                ],
            },
            Section {
                title: "Mouse & Cursor",
                rows: &[
                    Row::Umbriel("input.mouse.natural_scroll"),
                    Row::Umbriel("input.mouse.left_handed"),
                    Row::Umbriel("input.mouse.accel_profile"),
                    Row::Umbriel("input.mouse.sensitivity"),
                    Row::Umbriel("input.cursor.theme"),
                    Row::Umbriel("input.cursor.size"),
                    Row::Umbriel("input.cursor.hide_when_typing"),
                    Row::Umbriel("input.cursor.hide_timeout_ms"),
                ],
            },
            Section {
                title: "Recommended rules",
                rows: &[
                    Row::UmbrielRule("blur-kanade"),
                    Row::UmbrielRule("overview-wallpaper"),
                ],
            },
        ],
    },
    Page {
        name: "modules",
        title: "Modules",
        summary: "Choose which modules run when Kanade restarts. The Island core stays on.",
        group: "Advanced",
        icon: Icon::Grid,
        sections: &[Section {
            title: "",
            rows: &[Row::Key(MODULES)],
        }],
    },
    Page {
        name: "health",
        title: "Health & Doctor",
        summary: "Run kanade doctor to check the services Kanade needs.",
        group: "Advanced",
        icon: Icon::Check,
        sections: &[
            Section {
                title: "Checks",
                rows: &[Row::Health],
            },
            Section {
                title: "First start",
                rows: &[Row::Key("settings.health_notice")],
            },
        ],
    },
];

// the page showing `key`
pub fn page_of(key: &str) -> Option<&'static Page> {
    PAGES.iter().find(|page| {
        page.sections
            .iter()
            .flat_map(|section| section.rows)
            .any(|row| row.keys().contains(&key))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::{self, CORE};

    #[test]
    fn navigation_keeps_groups_together_and_everyday_pages_first() {
        for comp in [Compositor::Niri, Compositor::Umbriel, Compositor::None] {
            let pages = visible_pages(comp);
            let ids: Vec<_> = pages.iter().map(|p| p.name).collect();
            assert!(ids.starts_with(&["appearance", "displays"]));
            assert!(ids.windows(2).any(|pair| pair == ["lock", "login"]));
            assert!(ids.ends_with(&["modules", "health"]));
            let mut groups = std::collections::HashSet::new();
            for group in pages.chunk_by(|a, b| a.group == b.group) {
                assert!(groups.insert(group[0].group));
            }
        }
    }

    #[test]
    fn compositor_pages_and_routes_follow_detection() {
        for comp in [Compositor::Niri, Compositor::Umbriel, Compositor::None] {
            let shown = visible_pages(comp);
            let mut icons = std::collections::HashSet::new();
            for page in &shown {
                assert!(
                    icons.insert(page.icon),
                    "duplicate rail icon for {}",
                    page.name
                );
            }
            assert_eq!(
                shown.iter().any(|p| p.name == "niri"),
                comp == Compositor::Niri
            );
            assert_eq!(
                shown.iter().any(|p| p.name == "umbriel"),
                comp == Compositor::Umbriel
            );
            assert!(shown.iter().any(|p| p.name == "displays"));
            for requested in ["displays", "outputs"] {
                let routed = route_page(requested, comp);
                assert_eq!(routed, "displays");
                assert!(shown.iter().any(|page| page.name == routed));
            }
            for requested in ["compositor", "niri", "umbriel"] {
                let routed = route_page(requested, comp);
                assert!(shown.iter().any(|page| page.name == routed));
                if comp == Compositor::Umbriel {
                    assert_eq!(routed, "umbriel");
                }
                if comp == Compositor::Niri {
                    assert_eq!(routed, "niri");
                }
            }
            assert_eq!(route_page("dock", comp), "dock");
        }
    }

    #[test]
    fn every_setting_is_shown_once_or_owned_by_another_control() {
        let shown: Vec<&str> = PAGES
            .iter()
            .flat_map(|page| page.sections)
            .flat_map(|section| section.rows)
            .flat_map(Row::keys)
            .collect();
        let settings: Vec<&str> = modules::ALL
            .iter()
            .flat_map(|module| module.settings)
            .map(|setting| setting.key)
            .collect();

        for key in EXTERNAL_KEYS {
            assert!(settings.contains(key), "{key} remains in the config schema");
            assert!(
                !shown.contains(key),
                "{key} belongs to its own control surface"
            );
        }
        for key in LEGACY_KEYS {
            assert!(settings.contains(key), "{key} remains in the config schema");
            assert!(!shown.contains(key), "{key} is no longer shown");
        }
        for key in &settings {
            let times = shown.iter().filter(|&&shown| shown == *key).count();
            assert_eq!(
                times,
                usize::from(!EXTERNAL_KEYS.contains(key) && !LEGACY_KEYS.contains(key)),
                "{key} shows {times} times"
            );
        }
        assert_eq!(
            shown.len(),
            settings.len() - EXTERNAL_KEYS.len() - LEGACY_KEYS.len()
        );
    }

    #[test]
    fn every_module_but_the_core_is_in_one_group() {
        let grouped: Vec<&str> = MODULE_GROUPS
            .iter()
            .flat_map(|(_, names)| names.iter().copied())
            .collect();

        for module in modules::ALL.iter().filter(|module| module.name != CORE) {
            let times = grouped.iter().filter(|&&name| name == module.name).count();
            assert_eq!(times, 1, "{} is in {times} groups", module.name);
        }

        assert_eq!(grouped.len(), modules::ALL.len() - 1);
    }

    #[test]
    fn every_niri_row_is_an_option_listed_once() {
        let rows: Vec<&str> = PAGES
            .iter()
            .flat_map(|page| page.sections)
            .flat_map(|section| section.rows)
            .filter_map(|row| match row {
                Row::Niri(path) => Some(*path),
                _ => None,
            })
            .collect();

        for path in &rows {
            assert!(
                super::super::niri::item(path).is_some(),
                "{path} is no option"
            );
            assert_eq!(rows.iter().filter(|&row| row == path).count(), 1, "{path}");
        }
        assert_eq!(rows.len(), super::super::niri::ITEMS.len());
    }

    #[test]
    fn every_niri_rule_is_a_preset_listed_once() {
        let rules: Vec<&str> = PAGES
            .iter()
            .flat_map(|page| page.sections)
            .flat_map(|section| section.rows)
            .filter_map(|row| match row {
                Row::NiriRule(id) => Some(*id),
                _ => None,
            })
            .collect();

        for id in &rules {
            assert!(
                crate::niri_config::preset(id).is_some(),
                "{id} is no preset"
            );
            assert_eq!(rules.iter().filter(|&rule| rule == id).count(), 1, "{id}");
        }
        assert_eq!(rules.len(), crate::niri_config::PRESETS.len());
    }

    #[test]
    fn every_umbriel_row_is_an_option_listed_once() {
        let rows: Vec<&str> = PAGES
            .iter()
            .flat_map(|page| page.sections)
            .flat_map(|section| section.rows)
            .filter_map(|row| match row {
                Row::Umbriel(path) => Some(*path),
                _ => None,
            })
            .collect();

        for path in &rows {
            assert!(
                super::super::umbriel::item(path).is_some(),
                "{path} is no option"
            );
            assert_eq!(rows.iter().filter(|&row| row == path).count(), 1, "{path}");
        }
        assert_eq!(rows.len(), super::super::umbriel::ITEMS.len());
    }

    #[test]
    fn every_umbriel_rule_is_a_preset_listed_once() {
        let rules: Vec<&str> = PAGES
            .iter()
            .flat_map(|page| page.sections)
            .flat_map(|section| section.rows)
            .filter_map(|row| match row {
                Row::UmbrielRule(id) => Some(*id),
                _ => None,
            })
            .collect();

        for id in &rules {
            assert!(
                crate::umbriel_config::rules::preset(id).is_some(),
                "{id} is no preset"
            );
            assert_eq!(rules.iter().filter(|&rule| rule == id).count(), 1, "{id}");
        }
        assert_eq!(rules.len(), crate::umbriel_config::rules::PRESETS.len());
    }

    #[test]
    fn page_names_are_unique() {
        for (index, page) in PAGES.iter().enumerate() {
            assert!(PAGES[..index].iter().all(|other| other.name != page.name));
        }
    }
}
