//! Catalog of niri `config.kdl` options exposed by the settings page.

use crate::config::Choices;

/// What sets an option, by the kind of value niri takes.
pub enum Control {
    /// A node with no value: there or not.
    Flag,

    /// A ring, border or shadow, which niri turns on or off by a flag each: `on` wins over `off`.
    /// `bare_on`: a block of the option's path in the top-level config, with neither flag, turns
    /// it on (niri reads `border { width 1 }` as a border that is on), so off needs an `off`.
    Drawn {
        on: &'static str,
        off: &'static str,
        default_on: bool,
        bare_on: bool,
    },

    Number(Number),

    /// One of a few names; `default` is the one niri uses unset, none if it has no name for it.
    Choice {
        options: &'static Choices,
        default: &'static str,
    },

    /// Free text, with an example that is also a value niri accepts.
    Text {
        example: &'static str,
    },
}

/// A number stepped from `least` to `most`, which niri may take beyond: the page keeps to what
/// reads well.
pub struct Number {
    pub least: f64,
    pub most: f64,
    pub step: f64,
    pub decimals: usize,

    /// What niri uses unset, none if it has no number for it.
    pub default: Option<f64>,
    pub unit: &'static str,
}

/// An option of niri's config the page offers.
pub struct Item {
    /// The engine's dotted path, which names the row; a ring's, border's or shadow's is its node.
    pub path: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub control: Control,
}

impl Item {
    /// The engine paths the option reads and writes.
    pub fn paths(&self) -> Vec<&'static str> {
        match self.control {
            Control::Drawn { on, off, .. } => vec![on, off],
            _ => vec![self.path],
        }
    }
}

const fn flag(path: &'static str, label: &'static str, help: &'static str) -> Item {
    Item {
        path,
        label,
        help,
        control: Control::Flag,
    }
}

const fn drawn(
    path: &'static str,
    on: &'static str,
    off: &'static str,
    (default_on, bare_on): (bool, bool),
    label: &'static str,
    help: &'static str,
) -> Item {
    Item {
        path,
        label,
        help,
        control: Control::Drawn {
            on,
            off,
            default_on,
            bare_on,
        },
    }
}

#[allow(clippy::too_many_arguments)]
const fn number(
    path: &'static str,
    label: &'static str,
    help: &'static str,
    (least, most, step): (f64, f64, f64),
    decimals: usize,
    default: Option<f64>,
    unit: &'static str,
) -> Item {
    Item {
        path,
        label,
        help,
        control: Control::Number(Number {
            least,
            most,
            step,
            decimals,
            default,
            unit,
        }),
    }
}

const fn choice(
    path: &'static str,
    label: &'static str,
    help: &'static str,
    options: &'static Choices,
    default: &'static str,
) -> Item {
    Item {
        path,
        label,
        help,
        control: Control::Choice { options, default },
    }
}

const fn text(
    path: &'static str,
    label: &'static str,
    help: &'static str,
    example: &'static str,
) -> Item {
    Item {
        path,
        label,
        help,
        control: Control::Text { example },
    }
}

static CENTER: Choices = Choices::named(&["never", "always", "on-overflow"]);
static DISPLAY: Choices = Choices::named(&["normal", "tabbed"]);
static MOD_KEY: Choices = Choices::named(&["Super", "Alt", "Mod3", "Mod5", "Ctrl"]);
static TRACK: Choices = Choices::labeled(
    &["global", "window"],
    &[("global", "One for all"), ("window", "Per window")],
);
static PROFILE: Choices = Choices::named(&["adaptive", "flat"]);
static TOUCHPAD_SCROLL: Choices =
    Choices::named(&["two-finger", "edge", "on-button-down", "no-scroll"]);
static MOUSE_SCROLL: Choices = Choices::named(&["on-button-down", "no-scroll"]);
static CLICK: Choices = Choices::named(&["button-areas", "clickfinger"]);

const GAPS: (f64, f64, f64) = (0.0, 128.0, 4.0);
const WIDTH: (f64, f64, f64) = (1.0, 16.0, 1.0);
const STRUT: (f64, f64, f64) = (-64.0, 64.0, 4.0);
const SPEED: (f64, f64, f64) = (-1.0, 1.0, 0.1);
const FACTOR: (f64, f64, f64) = (0.1, 10.0, 0.1);

/// Every option, by path; the layout names the rows and their sections.
pub static ITEMS: &[Item] = &[
    // Layout
    number(
        "layout.gaps",
        "Gaps",
        "Space between windows, and around them at the screen's edge",
        GAPS,
        0,
        Some(16.0),
        "px",
    ),
    choice(
        "layout.center-focused-column",
        "Center the focused column",
        "When the column you focus is brought to the middle of the screen",
        &CENTER,
        "never",
    ),
    flag(
        "layout.always-center-single-column",
        "Center a single column",
        "Keep a column in the middle when it is the only one on the workspace",
    ),
    flag(
        "layout.empty-workspace-above-first",
        "Empty workspace above the first",
        "Keep an empty workspace above the first one, as there is one below the last",
    ),
    choice(
        "layout.default-column-display",
        "New columns show",
        "Whether the windows of a new column stack, or sit under tabs",
        &DISPLAY,
        "normal",
    ),
    number(
        "layout.struts.left",
        "Strut, left",
        "Space kept clear at the left of the screen, on top of the gaps",
        STRUT,
        0,
        Some(0.0),
        "px",
    ),
    number(
        "layout.struts.right",
        "Strut, right",
        "Space kept clear at the right of the screen, on top of the gaps",
        STRUT,
        0,
        Some(0.0),
        "px",
    ),
    number(
        "layout.struts.top",
        "Strut, top",
        "Space kept clear at the top of the screen, on top of the gaps",
        STRUT,
        0,
        Some(0.0),
        "px",
    ),
    number(
        "layout.struts.bottom",
        "Strut, bottom",
        "Space kept clear at the bottom of the screen, on top of the gaps",
        STRUT,
        0,
        Some(0.0),
        "px",
    ),
    // Focus ring and border
    drawn(
        "layout.focus-ring",
        "layout.focus-ring.on",
        "layout.focus-ring.off",
        (true, false),
        "Focus ring",
        "A ring drawn around the focused window, outside it",
    ),
    number(
        "layout.focus-ring.width",
        "Focus ring width",
        "How thick the ring is",
        WIDTH,
        0,
        Some(4.0),
        "px",
    ),
    text(
        "layout.focus-ring.active-color",
        "Focus ring color",
        "Around the focused window, as #rrggbb or a CSS color name",
        "deepskyblue",
    ),
    text(
        "layout.focus-ring.inactive-color",
        "Focus ring color, unfocused",
        "Around the focused window of an output that is not the focused one, as #rrggbb or a CSS color name",
        "dimgray",
    ),
    drawn(
        "layout.border",
        "layout.border.on",
        "layout.border.off",
        (false, true),
        "Border",
        "A border drawn around every window, inside its edge",
    ),
    number(
        "layout.border.width",
        "Border width",
        "How thick the border is",
        WIDTH,
        0,
        Some(4.0),
        "px",
    ),
    text(
        "layout.border.active-color",
        "Border color",
        "Around the focused window, as #rrggbb or a CSS color name",
        "orange",
    ),
    text(
        "layout.border.inactive-color",
        "Border color, unfocused",
        "Around the other windows, as #rrggbb or a CSS color name",
        "dimgray",
    ),
    drawn(
        "layout.shadow",
        "layout.shadow.on",
        "layout.shadow.off",
        (false, false),
        "Window shadows",
        "A soft shadow behind every window",
    ),
    // Input
    flag(
        "input.warp-mouse-to-focus",
        "Warp the pointer to focus",
        "Move the pointer to a window when the keyboard focuses it",
    ),
    flag(
        "input.focus-follows-mouse",
        "Focus follows the pointer",
        "Focus a window when the pointer moves onto it",
    ),
    flag(
        "input.workspace-auto-back-and-forth",
        "Workspace back and forth",
        "Switching to the workspace you are on by number goes back to the one before",
    ),
    flag(
        "input.disable-power-key-handling",
        "Leave the power key alone",
        "niri does nothing with the power key, so the system or another program can",
    ),
    choice(
        "input.mod-key",
        "Mod key",
        "The key the Mod in niri's key bindings stands for",
        &MOD_KEY,
        "Super",
    ),
    // Keyboard
    number(
        "input.keyboard.repeat-delay",
        "Repeat delay",
        "How long a key is held before it repeats",
        (100.0, 2000.0, 50.0),
        0,
        Some(600.0),
        "ms",
    ),
    number(
        "input.keyboard.repeat-rate",
        "Repeat rate",
        "How many times a second a held key repeats",
        (1.0, 100.0, 1.0),
        0,
        Some(25.0),
        "/s",
    ),
    flag(
        "input.keyboard.numlock",
        "Num Lock on at start",
        "Turn Num Lock on when niri starts",
    ),
    choice(
        "input.keyboard.track-layout",
        "Keyboard layout",
        "Whether the layout you switch to applies to every window or to each window on its own",
        &TRACK,
        "global",
    ),
    text(
        "input.keyboard.xkb.layout",
        "Layouts",
        "Comma-separated, like us,de. Empty uses the system's setting",
        "us",
    ),
    text(
        "input.keyboard.xkb.variant",
        "Variants",
        "One for each layout, comma-separated, like ,nodeadkeys",
        "intl",
    ),
    text(
        "input.keyboard.xkb.options",
        "Options",
        "xkb options, comma-separated, like ctrl:nocaps or grp:win_space_toggle",
        "ctrl:nocaps",
    ),
    // Touchpad
    flag(
        "input.touchpad.tap",
        "Tap to click",
        "A tap on the touchpad is a click",
    ),
    flag(
        "input.touchpad.natural-scroll",
        "Natural scrolling",
        "Content follows the fingers, as on a touch screen",
    ),
    flag(
        "input.touchpad.dwt",
        "Pause while typing",
        "Ignore the touchpad while keys are pressed",
    ),
    flag(
        "input.touchpad.left-handed",
        "Left-handed",
        "Swap the left and right buttons",
    ),
    flag(
        "input.touchpad.middle-emulation",
        "Middle click by both buttons",
        "Pressing the left and right buttons together is a middle click",
    ),
    number(
        "input.touchpad.accel-speed",
        "Pointer speed",
        "From -1 slowest to 1 fastest",
        SPEED,
        1,
        Some(0.0),
        "",
    ),
    choice(
        "input.touchpad.accel-profile",
        "Acceleration",
        "Adaptive speeds the pointer up with the finger; flat keeps it steady",
        &PROFILE,
        "adaptive",
    ),
    number(
        "input.touchpad.scroll-factor",
        "Scroll speed",
        "How far the content moves for the same scroll, 1 being as it is",
        FACTOR,
        1,
        Some(1.0),
        "\u{d7}",
    ),
    choice(
        "input.touchpad.scroll-method",
        "Scroll by",
        "Two fingers, an edge of the touchpad, or a button held while moving",
        &TOUCHPAD_SCROLL,
        "two-finger",
    ),
    choice(
        "input.touchpad.click-method",
        "Click by",
        "Zones at the bottom of the touchpad, or the number of fingers on it",
        &CLICK,
        "button-areas",
    ),
    // Mouse
    flag(
        "input.mouse.natural-scroll",
        "Natural scrolling",
        "Content follows the wheel, as on a touch screen",
    ),
    flag(
        "input.mouse.left-handed",
        "Left-handed",
        "Swap the left and right buttons",
    ),
    flag(
        "input.mouse.middle-emulation",
        "Middle click by both buttons",
        "Pressing the left and right buttons together is a middle click",
    ),
    number(
        "input.mouse.accel-speed",
        "Pointer speed",
        "From -1 slowest to 1 fastest",
        SPEED,
        1,
        Some(0.0),
        "",
    ),
    choice(
        "input.mouse.accel-profile",
        "Acceleration",
        "Adaptive speeds the pointer up with the hand; flat keeps it steady",
        &PROFILE,
        "adaptive",
    ),
    number(
        "input.mouse.scroll-factor",
        "Scroll speed",
        "How far the content moves for the same scroll, 1 being as it is",
        FACTOR,
        1,
        Some(1.0),
        "\u{d7}",
    ),
    choice(
        "input.mouse.scroll-method",
        "Scroll by",
        "A button held while moving, or no scrolling; unset is the wheel",
        &MOUSE_SCROLL,
        "",
    ),
    // Cursor
    text(
        "cursor.xcursor-theme",
        "Cursor theme",
        "The name of an installed cursor theme",
        "Adwaita",
    ),
    number(
        "cursor.xcursor-size",
        "Cursor size",
        "In pixels, for apps that follow niri",
        (8.0, 128.0, 4.0),
        0,
        Some(24.0),
        "px",
    ),
    flag(
        "cursor.hide-when-typing",
        "Hide while typing",
        "Hide the pointer when you type, until it moves",
    ),
    number(
        "cursor.hide-after-inactive-ms",
        "Hide when idle",
        "Hide the pointer after it has stayed still this long; unset never hides it",
        (100.0, 60000.0, 500.0),
        0,
        None,
        "ms",
    ),
    // Other
    number(
        "overview.zoom",
        "Overview zoom",
        "How small the workspaces are in the overview, 1 being their size",
        (0.1, 0.75, 0.05),
        2,
        Some(0.5),
        "",
    ),
    flag(
        "animations.off",
        "Turn animations off",
        "niri's own animations: window, workspace and overview movement",
    ),
    number(
        "animations.slowdown",
        "Animation slowdown",
        "How many times slower niri's animations run; 1 is their speed",
        (0.1, 5.0, 0.1),
        1,
        Some(1.0),
        "\u{d7}",
    ),
    flag(
        "prefer-no-csd",
        "Ask apps to skip their title bars",
        "Ask windows to leave out their own decorations",
    ),
    text(
        "screenshot-path",
        "Screenshot file",
        "Where screenshots are saved, with %Y-%m-%d style time codes",
        "~/Pictures/Screenshots/Screenshot from %Y-%m-%d %H-%M-%S.png",
    ),
];

/// The option of this path.
pub fn item(path: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|item| item.path == path)
}
