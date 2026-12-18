//! The Umbriel page's data and its worker: which options of Umbriel's `config.toml` the page
//! offers, what the file gives for each, and the queue that changes them. A change stages the
//! edit in memory and the row shows it as not saved; Save sends every staged change as one
//! transaction, which the engine validates and writes with one backup, and Discard drops them. The
//! file is not touched until then.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SendError, Sender};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use kanade_runtime::TextInput;
use kanade_runtime::service::Service;

use crate::config::Choices;
use crate::umbriel_config::{self, Binding, Editor, Reading, RuleInfo, RuleStatus};

use super::{Settings, WINDOW};

/// The page's name, as `kanade settings open` takes it.
pub const PAGE: &str = "umbriel";

/// What the footer says on the page when nothing else needs saying.
pub const STANDING: &str = "";

// how often the file's modification time is looked at while the page shows
const POLL: Duration = Duration::from_secs(1);

/// What sets an option, by the kind of value Umbriel takes.
pub enum Control {
    /// A boolean setting: true or false, with Umbriel's unset default.
    Flag(bool),

    Number(Number),

    /// One of a few options; `default` is the one Umbriel uses unset.
    Choice {
        options: &'static Choices,
        default: &'static str,
    },

    /// Free text, with an example.
    Text {
        example: &'static str,
    },
}

/// A number stepped from `least` to `most`.
pub struct Number {
    pub least: f64,
    pub most: f64,
    pub step: f64,
    pub decimals: usize,
    pub default: Option<f64>,
    pub unit: &'static str,
}

/// An option of Umbriel's config the page offers.
pub struct Item {
    pub path: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub control: Control,
}

impl Item {
    pub fn paths(&self) -> Vec<&'static str> {
        vec![self.path]
    }
}

const fn flag(path: &'static str, label: &'static str, help: &'static str) -> Item {
    Item {
        path,
        label,
        help,
        control: Control::Flag(false),
    }
}

const fn flag_on(path: &'static str, label: &'static str, help: &'static str) -> Item {
    Item {
        path,
        label,
        help,
        control: Control::Flag(true),
    }
}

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

static MODE: Choices = Choices::named(&["scrolling", "dwindle", "master", "stacking"]);
static CLIENT_MAXIMIZE: Choices = Choices::named(&["column", "edges"]);
static CENTER_FOCUSED: Choices = Choices::named(&["never", "always", "on_overflow"]);
static TAB_DISPLAY: Choices = Choices::named(&["normal", "tabbed"]);
static NEW_TAB_POS: Choices = Choices::named(&["end", "after_active"]);
static TAB_STYLE: Choices = Choices::named(&["titles", "indicator"]);
static TAB_OVERFLOW: Choices = Choices::named(&["scroll", "shrink"]);
static TITLE_BAR_MODE: Choices = Choices::named(&["off", "on", "negotiated", "forced"]);
static TITLE_ALIGN: Choices = Choices::named(&["left", "center", "right"]);
static BUTTON_POS: Choices = Choices::named(&["left", "right"]);
static BUTTON_GLYPH: Choices = Choices::named(&["always", "hover", "never"]);
static WORKSPACE_STYLE: Choices = Choices::named(&["slide", "reveal"]);
static FOLLOWS_MOUSE: Choices = Choices::named(&["off", "sloppy", "always"]);
static SCROLL_METHOD: Choices = Choices::named(&["two_finger", "edge", "none"]);
static CLICK_METHOD: Choices = Choices::named(&["button_areas", "clickfinger"]);
static TAP_BUTTON_MAP: Choices = Choices::named(&["left_right_middle", "left_middle_right"]);
static ACCEL_PROFILE: Choices = Choices::named(&["adaptive", "flat"]);

/// Every option, by path; the layout names the rows and their sections.
pub static ITEMS: &[Item] = &[
    // General & Session
    flag(
        "general.show_cheatsheet",
        "Keybind cheatsheet",
        "Show the keybind cheatsheet overlay on startup",
    ),
    flag_on(
        "general.xwayland",
        "XWayland",
        "Enable XWayland support for X11 applications",
    ),
    flag(
        "general.xwayland_native_resolution",
        "XWayland native resolution",
        "Expose physical monitor resolutions to X11 apps on scaled outputs",
    ),
    flag_on(
        "general.xwayland_xsettings",
        "XWayland XSETTINGS",
        "Announce interface scale and cursor theme to X11 apps via XSETTINGS",
    ),
    text(
        "general.xwayland_primary_output",
        "XWayland primary output",
        "Connector or monitor identity X11 apps treat as primary",
        "DP-1",
    ),
    flag_on(
        "general.nvidia_sync_workaround",
        "NVIDIA sync workaround",
        "Wait for GPU rendering on NVIDIA outputs without explicit sync",
    ),
    flag_on(
        "general.attach_modal_dialogs",
        "Attach modal dialogs",
        "Keep modal dialogs attached to and moving with their parent window",
    ),
    flag(
        "screencast.disable_dynamic_confirmation",
        "Skip screencast confirmation",
        "Allow target-changing keybinds during an active screen share without prompting",
    ),
    text(
        "general.autostart",
        "Autostart commands",
        "TOML array of commands started with the session, e.g. [\"kanade\", \"kitty\"]",
        "[\"kanade\", \"kitty\"]",
    ),
    text(
        "events.lid_close",
        "Lid close command",
        "Shell command run when the laptop lid closes",
        "umbriel msg output-disable eDP-1",
    ),
    text(
        "events.lid_open",
        "Lid open command",
        "Shell command run when the laptop lid opens",
        "umbriel msg output-enable eDP-1",
    ),
    // Effects
    text(
        "effects.border",
        "Border effect",
        "Preset or pool name from included effects, e.g. pulse or audio",
        "pulse",
    ),
    flag(
        "effects.border_unfocused",
        "Border effect on unfocused",
        "Draw the active border effect on every decorated window, not only the focused one",
    ),
    text(
        "effects.cursor",
        "Cursor effect",
        "Preset name for cursor effects, e.g. trail",
        "trail",
    ),
    text(
        "effects.screen_cast",
        "Screen cast effect",
        "Screen effect active only while an output is shared, e.g. vignette",
        "vignette",
    ),
    // Layout & Scrolling
    choice(
        "layout.mode",
        "Layout mode",
        "How windows are arranged: scrolling, dwindle, master, or stacking",
        &MODE,
        "scrolling",
    ),
    number(
        "layout.gap",
        "Gap",
        "Space between windows and screen edges",
        (0.0, 128.0, 1.0),
        0,
        Some(8.0),
        "px",
    ),
    text(
        "layout.extent_presets",
        "Extent presets",
        "Width presets for scrolling windows, e.g. [0.333, 0.5, 0.667]",
        "[0.333, 0.5, 0.667]",
    ),
    choice(
        "layout.client_maximize",
        "Client maximize",
        "What a window's own maximize button does: column or edges",
        &CLIENT_MAXIMIZE,
        "column",
    ),
    number(
        "layout.scrolling.default_extent_fraction",
        "Default extent fraction",
        "Initial fraction of screen width for new windows in scrolling mode",
        (0.1, 1.0, 0.05),
        2,
        Some(0.5),
        "",
    ),
    choice(
        "layout.scrolling.center_focused",
        "Center focused column",
        "When the scrolling strip centers the focused column",
        &CENTER_FOCUSED,
        "never",
    ),
    flag(
        "layout.scrolling.center_underfull_strip",
        "Center underfull strip",
        "Center columns when they do not fill the full screen width",
    ),
    flag(
        "layout.scrolling.center_on_overview_select",
        "Center on overview select",
        "Center the window picked from the overview",
    ),
    number(
        "layout.struts.left",
        "Left strut",
        "Outer reserved margin on the left screen edge",
        (0.0, 256.0, 1.0),
        0,
        Some(0.0),
        "px",
    ),
    number(
        "layout.struts.right",
        "Right strut",
        "Outer reserved margin on the right screen edge",
        (0.0, 256.0, 1.0),
        0,
        Some(0.0),
        "px",
    ),
    number(
        "layout.struts.top",
        "Top strut",
        "Outer reserved margin on the top screen edge",
        (0.0, 256.0, 1.0),
        0,
        Some(0.0),
        "px",
    ),
    number(
        "layout.struts.bottom",
        "Bottom strut",
        "Outer reserved margin on the bottom screen edge",
        (0.0, 256.0, 1.0),
        0,
        Some(0.0),
        "px",
    ),
    flag_on(
        "layout.stacking.drop_zones",
        "Stacking drop zones",
        "Enable edge and corner snap zones when dragging in stacking layout",
    ),
    // Tabs
    choice(
        "layout.tabs.default_display",
        "Default tab display",
        "Start new columns in normal or tabbed mode",
        &TAB_DISPLAY,
        "normal",
    ),
    choice(
        "layout.tabs.new_tab_position",
        "New tab position",
        "Where new tabs are inserted in a tab group",
        &NEW_TAB_POS,
        "end",
    ),
    flag(
        "layout.tabs.middle_click_closes",
        "Middle-click closes tab",
        "Close a tab when middle-clicking its title in the tab bar",
    ),
    flag_on(
        "appearance.tab_bar.visible",
        "Show tab bar",
        "Draw tab bars above tabbed window groups",
    ),
    choice(
        "appearance.tab_bar.style",
        "Tab bar style",
        "Show full tab titles or compact indicator slots",
        &TAB_STYLE,
        "titles",
    ),
    number(
        "appearance.tab_bar.height",
        "Tab bar height",
        "Height of the tab bar in pixels",
        (12.0, 64.0, 1.0),
        0,
        Some(24.0),
        "px",
    ),
    number(
        "appearance.tab_bar.gap",
        "Tab bar gap",
        "Space between tab bar and window (-1 follows layout.gap)",
        (-1.0, 64.0, 1.0),
        0,
        Some(-1.0),
        "px",
    ),
    text(
        "appearance.tab_bar.font",
        "Tab bar font",
        "Font family and optional size for tab bar titles",
        "sans 10",
    ),
    flag(
        "appearance.tab_bar.hide_when_single",
        "Hide single-tab bar",
        "Hide the tab bar when a group contains only one window",
    ),
    number(
        "appearance.tab_bar.max_tabs",
        "Max visible tabs",
        "Maximum tab slots shown before overflow (0 = unlimited)",
        (0.0, 32.0, 1.0),
        0,
        Some(0.0),
        "",
    ),
    choice(
        "appearance.tab_bar.overflow",
        "Tab overflow",
        "Scroll or shrink tabs when more than max_tabs are open",
        &TAB_OVERFLOW,
        "scroll",
    ),
    // Appearance & Blur
    flag(
        "appearance.prefer_no_csd",
        "Prefer server decorations",
        "Ask applications to omit client-side titlebars and borders",
    ),
    number(
        "appearance.border_width",
        "Border width",
        "Width of the active window border",
        (0.0, 32.0, 1.0),
        0,
        Some(2.0),
        "px",
    ),
    number(
        "appearance.outer_border_width",
        "Outer border width",
        "Width of the secondary outer border",
        (0.0, 32.0, 1.0),
        0,
        Some(0.0),
        "px",
    ),
    number(
        "appearance.corner_radius",
        "Corner radius",
        "Corner rounding radius for client windows",
        (0.0, 64.0, 1.0),
        0,
        Some(10.0),
        "px",
    ),
    flag(
        "appearance.blur.enabled",
        "Enable blur",
        "Blur translucent backgrounds behind windows and surfaces",
    ),
    number(
        "appearance.blur.radius",
        "Blur radius",
        "Gaussian blur filter radius",
        (0.0, 64.0, 1.0),
        0,
        Some(5.0),
        "px",
    ),
    number(
        "appearance.blur.passes",
        "Blur passes",
        "Number of blur rendering passes",
        (1.0, 10.0, 1.0),
        0,
        Some(2.0),
        "",
    ),
    flag_on(
        "appearance.blur.client_requests",
        "Allow client blur requests",
        "Honor ext_background_effect_v1 blur requests from applications",
    ),
    number(
        "appearance.blur.noise",
        "Blur noise",
        "Subtle grain added to blurred surfaces to prevent banding",
        (0.0, 0.5, 0.01),
        2,
        Some(0.02),
        "",
    ),
    number(
        "appearance.blur.contrast",
        "Blur contrast",
        "Contrast multiplier applied to blurred backdrops",
        (0.0, 2.0, 0.05),
        2,
        Some(0.9),
        "",
    ),
    number(
        "appearance.blur.brightness",
        "Blur brightness",
        "Brightness multiplier applied to blurred backdrops",
        (0.0, 2.0, 0.05),
        2,
        Some(0.9),
        "",
    ),
    number(
        "appearance.blur.saturation",
        "Blur saturation",
        "Saturation multiplier applied to blurred backdrops",
        (0.0, 2.0, 0.05),
        2,
        Some(1.1),
        "",
    ),
    flag_on(
        "appearance.shadow.enabled",
        "Window shadows",
        "Render drop shadows under floating and active windows",
    ),
    number(
        "appearance.shadow.softness",
        "Shadow softness",
        "Blur spread radius of window drop shadows",
        (0.0, 64.0, 1.0),
        0,
        Some(10.0),
        "px",
    ),
    number(
        "appearance.shadow.offset_x",
        "Shadow X offset",
        "Horizontal drop shadow offset",
        (-32.0, 32.0, 1.0),
        0,
        Some(2.0),
        "px",
    ),
    number(
        "appearance.shadow.offset_y",
        "Shadow Y offset",
        "Vertical drop shadow offset",
        (-32.0, 32.0, 1.0),
        0,
        Some(2.0),
        "px",
    ),
    // Title Bar
    choice(
        "appearance.title_bar.mode",
        "Title bar mode",
        "When server-side title bars are shown",
        &TITLE_BAR_MODE,
        "off",
    ),
    number(
        "appearance.title_bar.height",
        "Title bar height",
        "Height of window title bars in pixels",
        (16.0, 64.0, 1.0),
        0,
        Some(28.0),
        "px",
    ),
    text(
        "appearance.title_bar.font",
        "Title bar font",
        "Font family and optional size for title bar text",
        "sans 10",
    ),
    choice(
        "appearance.title_bar.title_align",
        "Title alignment",
        "Horizontal alignment of the window title",
        &TITLE_ALIGN,
        "left",
    ),
    choice(
        "appearance.title_bar.button_position",
        "Button position",
        "Side of the title bar holding window control buttons",
        &BUTTON_POS,
        "right",
    ),
    choice(
        "appearance.title_bar.button_glyph",
        "Button glyphs",
        "When close, maximize, and minimize symbols are drawn",
        &BUTTON_GLYPH,
        "hover",
    ),
    flag_on(
        "appearance.title_bar.button_background",
        "Button backgrounds",
        "Draw colored pill backgrounds behind title bar symbols",
    ),
    number(
        "appearance.title_bar.button_size",
        "Button size",
        "Title bar button diameter (-1 derives from height)",
        (-1.0, 64.0, 1.0),
        0,
        Some(-1.0),
        "px",
    ),
    number(
        "appearance.title_bar.button_gap",
        "Button gap",
        "Space between neighboring title bar buttons",
        (0.0, 32.0, 1.0),
        0,
        Some(8.0),
        "px",
    ),
    number(
        "appearance.title_bar.button_padding",
        "Button edge padding",
        "Space between buttons and bar edge (-1 matches vertical padding)",
        (-1.0, 32.0, 1.0),
        0,
        Some(-1.0),
        "px",
    ),
    number(
        "appearance.title_bar.button_corner_radius",
        "Button corner radius",
        "Rounding radius of title bar buttons (-1 follows corner_radius)",
        (-1.0, 32.0, 1.0),
        0,
        Some(-1.0),
        "px",
    ),
    // Colors
    text(
        "colors.background",
        "Background color",
        "Default compositor background hex color (#rrggbb or #rrggbbaa)",
        "#rrggbbaa",
    ),
    text(
        "colors.backdrop",
        "Backdrop color",
        "Fallback lock-screen backdrop hex color",
        "#rrggbbaa",
    ),
    text(
        "colors.insert_hint",
        "Insert hint color",
        "Highlight color when dragging a window into a new slot",
        "#rrggbbaa",
    ),
    text(
        "colors.border.focused",
        "Focused border color",
        "Border hex color for the focused window",
        "#rrggbb",
    ),
    text(
        "colors.border.unfocused",
        "Unfocused border color",
        "Border hex color for unfocused windows",
        "#rrggbb",
    ),
    text(
        "colors.tab_bar.active",
        "Active tab color",
        "Accent hex color for the active tab in a tab bar",
        "#rrggbb",
    ),
    text(
        "colors.tab_bar.urgent",
        "Urgent tab color",
        "Accent hex color for an urgent tab in a tab bar",
        "#rrggbb",
    ),
    // Animations
    flag_on(
        "animation.enabled",
        "Enable animations",
        "Animate window movement, resizing, and workspace transitions",
    ),
    number(
        "animation.duration_ms",
        "Animation duration",
        "Default duration unless a transition has its own timing",
        (1.0, 10000.0, 25.0),
        0,
        Some(250.0),
        "ms",
    ),
    text(
        "animation.curve",
        "Animation curve",
        "Easing curve name or spring spec, e.g. easeout or spring:1,900",
        "easeout",
    ),
    flag_on(
        "animation.windows_opacity.enabled",
        "Animate opacity changes",
        "Fade window-rule opacity and blur on focus changes",
    ),
    flag_on(
        "animation.windows_minimize.enabled",
        "Animate minimize",
        "Fade and shrink floating windows when minimizing or restoring",
    ),
    number(
        "animation.windows_minimize.scale",
        "Minimize target scale",
        "End scale when minimizing (1.0 fades without shrinking)",
        (0.1, 1.0, 0.05),
        2,
        Some(0.5),
        "",
    ),
    choice(
        "animation.workspaces.style",
        "Workspace transition",
        "Reveal requires a workspace shader preset in your includes",
        &WORKSPACE_STYLE,
        "slide",
    ),
    number(
        "animation.dialogs.dim",
        "Modal dialog dim",
        "Shade amount over a parent window while a modal dialog is open",
        (0.0, 1.0, 0.05),
        2,
        Some(0.3),
        "",
    ),
    number(
        "animation.dim_unfocused.dim",
        "Dim unfocused windows",
        "Darken unfocused windows (0.0 disables dimming)",
        (0.0, 1.0, 0.05),
        2,
        Some(0.0),
        "",
    ),
    // Overview & Hot Corners
    flag_on(
        "overview.titles",
        "Overview titles",
        "Show window titles along the bottom of overview cards",
    ),
    flag_on(
        "overview.close_buttons",
        "Overview close buttons",
        "Show close buttons on window cards in the overview",
    ),
    flag_on(
        "overview.spread.all_workspaces",
        "Spread all workspaces",
        "Include windows from every workspace in spread overview",
    ),
    flag_on(
        "overview.spread.all_outputs",
        "Spread all outputs",
        "Gather windows from all monitors onto the invoking output in spread overview",
    ),
    flag(
        "hot_corners.top_left.enabled",
        "Top-left hot corner",
        "Trigger an action when pushing the pointer into the top-left corner",
    ),
    number(
        "hot_corners.top_left.delay_ms",
        "Hot corner delay",
        "Hover dwell time before the top-left hot corner fires",
        (0.0, 2000.0, 50.0),
        0,
        Some(500.0),
        "ms",
    ),
    text(
        "hot_corners.top_left.action",
        "Hot corner action",
        "Compositor action triggered by the top-left hot corner",
        "overview-open",
    ),
    // Input & Focus
    flag_on(
        "input.middle_click_paste",
        "Middle click paste",
        "Paste primary selection when middle mouse button is pressed",
    ),
    flag_on(
        "input.client_window_drag",
        "Client window drag",
        "Allow clients to initiate interactive window move or resize",
    ),
    flag(
        "input.tiled_edge_resize",
        "Tiled edge resize",
        "Resize tiled windows by dragging their edges with the pointer",
    ),
    flag(
        "input.x11_input_allow",
        "Allow X11 input control",
        "Let X11 apps synthesize desktop input without prompting",
    ),
    choice(
        "input.focus.follows_mouse",
        "Focus follows mouse",
        "Pointer focus policy: off, sloppy, or always",
        &FOLLOWS_MOUSE,
        "off",
    ),
    flag_on(
        "input.focus.hover_raises",
        "Hover raises",
        "Raise window to front when focused by hovering",
    ),
    number(
        "input.focus.hover_raise_delay_ms",
        "Hover raise delay",
        "Milliseconds to wait before raising a hovered window",
        (0.0, 2000.0, 50.0),
        0,
        Some(0.0),
        "ms",
    ),
    flag_on(
        "input.focus.refocus_raises",
        "Refocus raises",
        "Raise windows when refocused after workspace or layer switches",
    ),
    // Keyboard
    text(
        "input.keyboard.layout",
        "Keyboard layout",
        "XKB layout code, e.g. us, de, or us,kh",
        "us",
    ),
    text(
        "input.keyboard.variant",
        "Keyboard variant",
        "Optional XKB layout variant, e.g. colemak or intl",
        "",
    ),
    text(
        "input.keyboard.options",
        "Keyboard options",
        "Comma-separated XKB options, e.g. grp:ctrl_space_toggle",
        "grp:ctrl_space_toggle",
    ),
    number(
        "input.keyboard.repeat_delay",
        "Repeat delay",
        "Delay in milliseconds before key repetition starts",
        (100.0, 2000.0, 25.0),
        0,
        Some(600.0),
        "ms",
    ),
    number(
        "input.keyboard.repeat_rate",
        "Repeat rate",
        "Number of repeated key characters per second",
        (1.0, 100.0, 1.0),
        0,
        Some(25.0),
        "/s",
    ),
    flag_on(
        "input.keyboard.numlock_toggle",
        "NumLock on startup",
        "Turn on NumLock when the compositor starts",
    ),
    // Touchpad
    flag(
        "input.touchpad.tap",
        "Tap to click",
        "A tap on the touchpad is treated as a mouse click",
    ),
    flag(
        "input.touchpad.natural_scroll",
        "Natural scrolling",
        "Touchpad scrolling direction follows finger movement",
    ),
    flag(
        "input.touchpad.disable_while_typing",
        "Pause while typing",
        "Ignore touchpad input while typing on the keyboard",
    ),
    flag(
        "input.touchpad.drag_lock",
        "Drag lock",
        "Keep tap-and-drag active briefly after lifting your finger",
    ),
    choice(
        "input.touchpad.scroll_method",
        "Scroll method",
        "Touchpad scroll gesture: two-finger, edge, or none",
        &SCROLL_METHOD,
        "two_finger",
    ),
    choice(
        "input.touchpad.click_method",
        "Click method",
        "Touchpad click zones: button areas or clickfinger",
        &CLICK_METHOD,
        "button_areas",
    ),
    choice(
        "input.touchpad.tap_button_map",
        "Tap button map",
        "Multi-finger tap mapping for right and middle click",
        &TAP_BUTTON_MAP,
        "left_right_middle",
    ),
    choice(
        "input.touchpad.accel_profile",
        "Acceleration profile",
        "Pointer acceleration curve for the touchpad",
        &ACCEL_PROFILE,
        "adaptive",
    ),
    number(
        "input.touchpad.sensitivity",
        "Touchpad speed",
        "Pointer speed adjustment from -1.0 (slow) to 1.0 (fast)",
        (-1.0, 1.0, 0.1),
        1,
        Some(0.0),
        "",
    ),
    // Mouse & Cursor
    flag(
        "input.mouse.natural_scroll",
        "Natural scrolling",
        "Mouse wheel scrolling direction follows content movement",
    ),
    flag(
        "input.mouse.left_handed",
        "Left-handed mouse",
        "Swap primary and secondary mouse buttons",
    ),
    choice(
        "input.mouse.accel_profile",
        "Acceleration profile",
        "Pointer acceleration curve for mice",
        &ACCEL_PROFILE,
        "adaptive",
    ),
    number(
        "input.mouse.sensitivity",
        "Mouse speed",
        "Pointer speed adjustment from -1.0 (slow) to 1.0 (fast)",
        (-1.0, 1.0, 0.1),
        1,
        Some(0.0),
        "",
    ),
    text(
        "input.cursor.theme",
        "Cursor theme",
        "Name of the XCursor theme",
        "Adwaita",
    ),
    number(
        "input.cursor.size",
        "Cursor size",
        "Size of the cursor pointer in pixels",
        (8.0, 128.0, 4.0),
        0,
        Some(24.0),
        "px",
    ),
    flag(
        "input.cursor.hide_when_typing",
        "Hide cursor while typing",
        "Hide the pointer while typing on the keyboard",
    ),
    number(
        "input.cursor.hide_timeout_ms",
        "Hide cursor after idle",
        "Idle milliseconds before hiding the cursor (0 disables)",
        (0.0, 30000.0, 500.0),
        0,
        Some(0.0),
        "ms",
    ),
];

static OPEN_STYLE: Choices = Choices::labeled(
    &["popin", "zoom", "slide", "fade", "none"],
    &[("popin", "Pop in")],
);
static SWIPE: Choices = Choices::labeled(
    &["workspaces", "overview", "overview_spread", "none"],
    &[("overview_spread", "Spread")],
);

const fn timing(path: &'static str, label: &'static str) -> Item {
    number(
        path,
        label,
        "Use easeout for a fixed duration. Reset duration before using a spring.",
        (1.0, 10000.0, 25.0),
        0,
        None,
        "ms",
    )
}

const fn swipe(path: &'static str, label: &'static str) -> Item {
    choice(
        path,
        label,
        "Choose Workspaces for native touchpad navigation along the display’s workspace axis",
        &SWIPE,
        "workspaces",
    )
}

// Each layout row can group related fields. They still read, stage and reset independently.
pub fn related(path: &str) -> &'static [Item] {
    static WINDOWS_IN: &[Item] = &[
        flag_on(
            "animation.windows_in.enabled",
            "Animate window opening",
            "Animate new windows when an app launches or opens another window",
        ),
        choice(
            "animation.windows_in.style",
            "Opening style",
            "Choose how new windows appear",
            &OPEN_STYLE,
            "popin",
        ),
        number(
            "animation.windows_in.scale",
            "Opening scale",
            "Starting size for scale animations",
            (0.1, 1.0, 0.05),
            2,
            Some(0.5),
            "",
        ),
        timing("animation.windows_in.duration_ms", "Opening duration"),
        text(
            "animation.windows_in.curve",
            "Opening curve",
            "Easing curve or spring for new windows",
            "easeout",
        ),
    ];
    static WINDOWS_MINIMIZE: &[Item] = &[
        timing(
            "animation.windows_minimize.duration_ms",
            "Minimize duration",
        ),
        text(
            "animation.windows_minimize.curve",
            "Minimize curve",
            "Easing curve or spring for minimize and restore",
            "spring:1,1200",
        ),
    ];
    static WORKSPACES: &[Item] = &[
        flag_on(
            "animation.workspaces.enabled",
            "Animate workspace switches",
            "Animate transitions between workspaces",
        ),
        timing("animation.workspaces.duration_ms", "Workspace duration"),
        text(
            "animation.workspaces.curve",
            "Workspace curve",
            "Easing curve or spring for workspace switches",
            "easeout",
        ),
        text(
            "animation.workspaces.effect",
            "Workspace reveal effect",
            "Name of an animation shader preset already included in your config",
            "workspace_wipe",
        ),
    ];
    static TOUCHPAD: &[Item] = &[
        swipe(
            "input.touchpad.gestures.three_finger.up",
            "Three-finger swipe up",
        ),
        swipe(
            "input.touchpad.gestures.three_finger.down",
            "Three-finger swipe down",
        ),
        swipe(
            "input.touchpad.gestures.three_finger.left",
            "Three-finger swipe left",
        ),
        swipe(
            "input.touchpad.gestures.three_finger.right",
            "Three-finger swipe right",
        ),
    ];
    match path {
        "animation.windows_opacity.enabled" => WINDOWS_IN,
        "animation.windows_minimize.scale" => WINDOWS_MINIMIZE,
        "animation.workspaces.style" => WORKSPACES,
        "input.touchpad.sensitivity" => TOUCHPAD,
        _ => &[],
    }
}

fn fields() -> impl Iterator<Item = &'static Item> {
    ITEMS
        .iter()
        .flat_map(|item| std::iter::once(item).chain(related(item.path)))
}

/// The option of this path.
pub fn item(path: &str) -> Option<&'static Item> {
    fields().find(|item| item.path == path)
}

/// What the file gives for an option.
#[derive(Debug, Clone, PartialEq)]
pub enum Current {
    Flag(bool),
    Number(f64),
    Text(String),
    Empty,
    Foreign(String),
}

/// An option as its row shows it.
pub struct Shown {
    pub current: Current,
    pub editable: bool,
    pub set: bool,
    pub default: bool,
    pub busy: bool,
    pub pending: bool,
    pub writing: bool,
    pub refused: Option<String>,
}

#[derive(Clone, PartialEq)]
struct Staged {
    row: &'static str,
    changes: Vec<(&'static str, Option<String>)>,
}

/// What the page knows of the config, kept in the `Settings` Service.
#[derive(Default)]
pub struct State {
    pub loaded: bool,
    pub installed: bool,
    pub config_missing: bool,
    values: HashMap<&'static str, Reading>,
    pub rules: Vec<RuleInfo>,
    pub(crate) blur: umbriel_config::rules::BlurRules,
    bindings: Vec<Binding>,
    pub not_editable: Option<String>,
    pub unreadable: Option<String>,
    busy: Vec<&'static str>,
    staged: Vec<Staged>,
    staged_values: HashMap<&'static str, Reading>,
    rebinds: Vec<(String, String)>,
    saving: bool,
    in_flight: Vec<Staged>,
    in_flight_rebinds: Vec<(String, String)>,
    saved: Option<String>,
    refused: HashMap<&'static str, String>,
    pub footer: Option<String>,
    pub undoable: bool,
    undo_after: Option<String>,
    undo_stamp: Option<Stamp>,
    undoing: bool,
    pub generation: u64,
    epoch: u64,
    resets: HashMap<&'static str, u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationPreset {
    Fade,
    Quick,
    Smooth,
}

impl AnimationPreset {
    pub const ALL: [Self; 3] = [Self::Fade, Self::Quick, Self::Smooth];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Fade => "fade",
            Self::Quick => "quick",
            Self::Smooth => "smooth",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "fade" => Some(Self::Fade),
            "quick" => Some(Self::Quick),
            "smooth" => Some(Self::Smooth),
            _ => None,
        }
    }
}

pub fn preset_values(preset: AnimationPreset) -> [(&'static str, Current); 9] {
    let (ms, style, scale) = match preset {
        AnimationPreset::Fade => (125.0, "fade", 1.0),
        AnimationPreset::Quick => (150.0, "popin", 0.75),
        AnimationPreset::Smooth => (250.0, "zoom", 0.5),
    };
    [
        ("animation.windows_in.style", Current::Text(style.into())),
        ("animation.windows_in.scale", Current::Number(scale)),
        ("animation.windows_minimize.scale", Current::Number(scale)),
        ("animation.windows_in.duration_ms", Current::Number(ms)),
        (
            "animation.windows_minimize.duration_ms",
            Current::Number(ms),
        ),
        ("animation.workspaces.duration_ms", Current::Number(ms)),
        // Umbriel rejects explicit durations with its default spring curves.
        (
            "animation.windows_in.curve",
            Current::Text("easeout".into()),
        ),
        (
            "animation.windows_minimize.curve",
            Current::Text("easeout".into()),
        ),
        (
            "animation.workspaces.curve",
            Current::Text("easeout".into()),
        ),
    ]
}

impl State {
    pub fn matches_preset(&self, preset: AnimationPreset) -> bool {
        preset_values(preset).iter().all(|(path, expected)| {
            item(path).is_some_and(|field| self.current(field) == *expected)
        })
    }

    pub fn stage_preset(&mut self, preset: AnimationPreset) {
        let fields = preset_values(preset);
        if !self.editable() || self.is_saving() || fields.iter().any(|(path, _)| self.is_busy(path))
        {
            return;
        }
        for (path, value) in fields {
            let raw = match value {
                Current::Text(text) => format!("\"{text}\""),
                Current::Number(number) => number.to_string(),
                Current::Flag(flag) => flag.to_string(),
                Current::Foreign(raw) => raw,
                Current::Empty => continue,
            };
            self.stage(path, vec![(path, Some(raw))]);
        }
    }

    pub fn shown(&self, item: &Item) -> Shown {
        let reading = self.reading(item.path);
        let set = matches!(reading, Reading::Own(_));
        let default = matches!(reading, Reading::Unset);
        let editable = self.loaded
            && !self.config_missing
            && self.unreadable.is_none()
            && self.not_editable.is_none();

        Shown {
            current: self.current(item),
            editable,
            set,
            default,
            busy: self.busy.contains(&item.path),
            pending: self.staged.iter().any(|staged| staged.row == item.path),
            writing: self.in_flight.iter().any(|staged| staged.row == item.path),
            refused: self.refused.get(item.path).cloned(),
        }
    }

    pub fn editable(&self) -> bool {
        self.loaded
            && !self.config_missing
            && self.unreadable.is_none()
            && self.not_editable.is_none()
    }

    pub fn has_staged(&self) -> bool {
        !self.staged.is_empty() || !self.rebinds.is_empty()
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn rebind_pending(&self, chord: &str) -> Option<&str> {
        self.rebinds
            .iter()
            .find(|(old, _)| old == chord)
            .map(|(_, new)| new.as_str())
    }

    fn stage_rebind(&mut self, old: String, new: String) {
        self.footer = None;
        self.saved = None;
        let new = new.trim().to_owned();
        if let Some(at) = self.rebinds.iter().position(|(o, _)| o == &old) {
            if new.is_empty() || new == old {
                self.rebinds.remove(at);
            } else {
                self.rebinds[at].1 = new;
            }
        } else if !new.is_empty() && new != old {
            self.rebinds.push((old, new));
        }
        self.generation += 1;
    }

    pub fn is_saving(&self) -> bool {
        self.saving
    }

    pub fn is_busy(&self, row: &str) -> bool {
        self.busy.contains(&row)
    }

    pub fn rule_status(&self, id: &str) -> Option<&RuleStatus> {
        self.rules.iter().find(|r| r.id == id).map(|r| &r.status)
    }

    fn reading(&self, path: &str) -> &Reading {
        self.staged_values
            .get(path)
            .or_else(|| self.values.get(path))
            .unwrap_or(&Reading::Unset)
    }

    pub fn current(&self, item: &Item) -> Current {
        if !self.loaded || self.unreadable.is_some() {
            return Current::Empty;
        }

        let given = match self.reading(item.path) {
            Reading::Unset => None,
            Reading::Own(val) => Some(val.as_str()),
        };

        match &item.control {
            Control::Flag(default) => match given {
                Some("true") => Current::Flag(true),
                Some("false") => Current::Flag(false),
                Some(foreign) => Current::Foreign(foreign.to_owned()),
                None => Current::Flag(*default),
            },
            Control::Number(spec) => match given {
                None => spec.default.map_or(Current::Empty, Current::Number),
                Some(shown) => shown
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .map_or_else(|| Current::Foreign(shown.to_owned()), Current::Number),
            },
            Control::Choice { default, .. } => match given {
                None if default.is_empty() => Current::Empty,
                None => Current::Text((*default).to_owned()),
                Some(shown) => Current::Text(unquote(shown)),
            },
            Control::Text { .. } => match given {
                None => Current::Text(String::new()),
                Some(shown) => Current::Text(unquote(shown)),
            },
        }
    }

    fn input_text(&self, item: &Item) -> String {
        match (&item.control, self.current(item)) {
            (Control::Number(spec), Current::Number(value)) => format_number(value, spec.decimals),
            (_, Current::Text(text) | Current::Foreign(text)) => text,
            _ => String::new(),
        }
    }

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

        let count = self.staged.len() + self.rebinds.len();
        if count > 0 {
            let changes = if count == 1 { "change" } else { "changes" };

            return Some((format!("{count} unsaved {changes}"), true));
        }

        self.saved.clone().map(|said| (said, false))
    }

    pub fn refuse(&mut self, row: &'static str, why: String) {
        self.footer = Some(why.clone());
        self.refused.insert(row, why);
        *self.resets.entry(row).or_default() += 1;
        self.generation += 1;
    }

    fn begin(&mut self, row: Option<&'static str>) {
        self.footer = None;
        self.saved = None;

        match row {
            Some(row) => {
                self.busy.push(row);
                self.refused.remove(row);
            }
            None => self.undoing = true,
        }
    }

    fn stage(&mut self, row: &'static str, changes: Vec<(&'static str, Option<String>)>) {
        self.footer = None;
        self.saved = None;
        self.refused.remove(row);

        let writing = self.in_flight.iter().any(|flying| flying.row == row);
        let differs = writing
            || changes.iter().any(|(path, value)| {
                let after = match value {
                    Some(val) => Reading::Own(val.clone()),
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

    fn restage(&mut self) {
        self.staged_values.clear();

        for staged in &self.staged {
            for (path, value) in &staged.changes {
                let reading = match value {
                    Some(val) => Reading::Own(val.clone()),
                    None => Reading::Unset,
                };
                self.staged_values.insert(path, reading);
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn flush(&mut self) -> Option<(Vec<(&'static str, Option<String>)>, Vec<(String, String)>)> {
        if (self.staged.is_empty() && self.rebinds.is_empty()) || self.saving {
            return None;
        }

        self.footer = None;
        self.saved = None;
        self.saving = true;
        self.in_flight = self.staged.clone();
        self.in_flight_rebinds = self.rebinds.clone();
        self.generation += 1;

        Some((
            self.staged
                .iter()
                .flat_map(|staged| staged.changes.iter().cloned())
                .collect(),
            self.rebinds.clone(),
        ))
    }

    fn discard(&mut self) {
        self.saving = false;
        self.in_flight.clear();
        self.in_flight_rebinds.clear();
        self.rebinds.clear();
        self.take_staged();
        self.footer = None;
        self.saved = None;
        self.generation += 1;
    }

    fn take_staged(&mut self) {
        for staged in std::mem::take(&mut self.staged) {
            *self.resets.entry(staged.row).or_default() += 1;
        }
        self.staged_values.clear();
    }

    fn done(&mut self, done: Done) {
        self.loaded = true;
        self.footer = done.reload_error;
        self.installed = done.read.installed;
        self.config_missing = done.read.config_missing;
        self.values = done.read.values;
        self.rules = done.read.rules;
        self.blur = done.read.blur;
        self.bindings = done.read.bindings;
        self.not_editable = done.read.not_editable;
        self.unreadable = done.read.unreadable;
        self.generation += 1;

        if done.save {
            self.saving = false;
            let flushed = std::mem::take(&mut self.in_flight);
            let flushed_rebinds = std::mem::take(&mut self.in_flight_rebinds);

            match done.outcome {
                Some(Ok(said)) => {
                    for staged in flushed {
                        if let Some(at) = self.staged.iter().position(|w| *w == staged) {
                            self.staged.remove(at);
                            *self.resets.entry(staged.row).or_default() += 1;
                        }
                    }
                    for pair in flushed_rebinds {
                        if let Some(at) = self.rebinds.iter().position(|w| *w == pair) {
                            self.rebinds.remove(at);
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
                Some(Err(why)) => self.footer = Some(why),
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
                match outcome {
                    Some(Err(why)) => self.footer = Some(why),
                    _ => {
                        self.undoable = false;
                        self.undo_after = None;
                    }
                }
            }
            _ => {
                if self.undoable && Some(done.stamp) != self.undo_stamp {
                    self.undoable = false;
                    self.undo_after = None;
                    self.undo_stamp = None;
                }
            }
        }
    }

    fn panicked(&mut self) {
        let busy = std::mem::take(&mut self.busy);
        for row in busy {
            *self.resets.entry(row).or_default() += 1;
        }
        self.undoing = false;
        self.saving = false;
        self.in_flight_rebinds.clear();
        self.in_flight.clear();
        self.footer = Some(String::from(
            "The thread editing Umbriel's config stopped unexpectedly; try again",
        ));
        self.generation += 1;
    }

    pub fn set_undoable(after: Option<String>) {
        let stamp = umbriel_config::target(None)
            .ok()
            .map(|file| Stamp::of(&file));
        let mut settings = Settings::write();
        settings.umbriel.undoable = true;
        settings.umbriel.undo_after = after;
        settings.umbriel.undo_stamp = stamp;
    }

    pub fn reopen(&mut self) {
        self.footer = None;
        self.saved = None;
        self.refused.clear();
        self.undoable = false;
        self.saving = false;
        self.rebinds.clear();
        self.in_flight_rebinds.clear();
        self.in_flight.clear();
        self.take_staged();
        self.epoch += 1;
        self.generation += 1;
    }
}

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

pub fn unquote(shown: &str) -> String {
    let trimmed = shown.trim();
    if (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
        || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
    {
        trimmed[1..trimmed.len() - 1].to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn reset_changes(item: &Item) -> Vec<(&'static str, Option<String>)> {
    vec![(item.path, None)]
}

thread_local! {
    static LOOKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static SYNCED: RefCell<HashMap<&'static str, (u64, String, u64)>> =
        RefCell::new(HashMap::new());
    static INPUTS: RefCell<HashMap<&'static str, &'static str>> = RefCell::new(HashMap::new());
}

pub fn input(item: &Item) -> &'static str {
    INPUTS.with_borrow_mut(|inputs| {
        *inputs.entry(item.path).or_insert_with(|| {
            Box::leak(format!("settings umbriel {}", item.path).into_boxed_str())
        })
    })
}

pub(crate) fn clear_inputs_cache() {
    LOOKED.set(u64::MAX);
    SYNCED.with_borrow_mut(|synced| *synced = HashMap::new());
}

pub fn sync_inputs(state: &State) {
    if LOOKED.get() == state.generation {
        return;
    }
    LOOKED.set(state.generation);

    SYNCED.with_borrow_mut(|synced| {
        for item in fields() {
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

pub fn load() {
    post(Job::Read);
}

pub fn change(row: &'static str, changes: Vec<(&'static str, Option<String>)>) {
    Settings::write().umbriel.stage(row, changes);
}

pub fn rebind(old: String, new: String) {
    Settings::write().umbriel.stage_rebind(old, new);
}

pub fn save() {
    let flushed = {
        let mut settings = Settings::write();
        settings.umbriel.flush()
    };
    let Some((changes, rebinds)) = flushed else {
        return;
    };

    post(Job::Save { changes, rebinds });
}

pub fn discard() {
    Settings::write().umbriel.discard();
    post(Job::Read);
}

pub fn undo() {
    let mut s = Settings::write();
    let after = s.umbriel.undo_after.clone();
    s.umbriel.begin(None);
    drop(s);
    post(Job::Undo { after });
}

pub fn apply_rule(id: &'static str) {
    let mut s = Settings::write();
    s.umbriel.begin(Some(id));
    drop(s);
    post(Job::ApplyRule { id });
}

pub fn remove_rule(id: &'static str) {
    let mut s = Settings::write();
    s.umbriel.begin(Some(id));
    drop(s);
    post(Job::RemoveRule { id });
}

pub fn create_default() {
    let mut s = Settings::write();
    s.umbriel.saving = true;
    s.umbriel.generation += 1;
    drop(s);
    post(Job::CreateDefault);
}

// Worker

enum Job {
    Read,
    Save {
        changes: Vec<(&'static str, Option<String>)>,
        rebinds: Vec<(String, String)>,
    },
    ApplyRule {
        id: &'static str,
    },
    RemoveRule {
        id: &'static str,
    },
    Undo {
        after: Option<String>,
    },
    CreateDefault,
}

#[derive(Default)]
struct Read {
    values: HashMap<&'static str, Reading>,
    rules: Vec<RuleInfo>,
    blur: umbriel_config::rules::BlurRules,
    bindings: Vec<Binding>,
    not_editable: Option<String>,
    unreadable: Option<String>,
    installed: bool,
    config_missing: bool,
}

struct Done {
    row: Option<&'static str>,
    undo: bool,
    save: bool,
    outcome: Option<Result<String, String>>,
    reload_error: Option<String>,
    written: bool,
    after: Option<String>,
    stamp: Stamp,
    read: Read,
}

#[derive(Clone, Copy, PartialEq)]
struct Stamp(Option<(i64, i64, u64)>);

impl Stamp {
    fn of(file: &Path) -> Stamp {
        Stamp(
            fs::metadata(file)
                .ok()
                .map(|meta| (meta.mtime(), meta.mtime_nsec(), meta.len())),
        )
    }
}

static WORKER: Mutex<Option<Sender<Job>>> = Mutex::new(None);

fn post(job: Job) {
    let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
    let mut job = Some(job);

    for _ in 0..2 {
        if worker.is_none() {
            *worker = spawn();
        }
        let (Some(sender), Some(posted)) = (worker.as_ref(), job.take()) else {
            break;
        };

        match sender.send(posted) {
            Ok(()) => return,
            Err(SendError(back)) => {
                job = Some(back);
                *worker = None;
            }
        }
    }
    drop(worker);

    if let Some(job) = job {
        let why = String::from("could not start the thread that edits Umbriel's config");
        let (row, undo, save) = row_of(&job);

        Settings::write().umbriel.done(Done {
            row,
            undo,
            save,
            outcome: (!matches!(job, Job::Read)).then_some(Err(why.clone())),
            reload_error: None,
            written: false,
            after: None,
            stamp: Stamp(None),
            read: Read {
                unreadable: Some(why),
                ..Read::default()
            },
        });
    }
}

fn spawn() -> Option<Sender<Job>> {
    let (sender, receiver) = mpsc::channel();

    thread::Builder::new()
        .name(String::from("kanade-umbriel-config"))
        .spawn(move || {
            if let Err(payload) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&receiver)))
            {
                crate::supervise::panicked("kanade-umbriel-config", &*payload);
                *WORKER.lock().unwrap_or_else(PoisonError::into_inner) = None;
                Settings::write().umbriel.panicked();
            }
        })
        .ok()
        .map(|_| sender)
}

fn row_of(job: &Job) -> (Option<&'static str>, bool, bool) {
    match job {
        Job::Save { .. } | Job::CreateDefault => (None, false, true),
        Job::ApplyRule { id } | Job::RemoveRule { id } => (Some(id), false, false),
        Job::Undo { .. } => (None, true, false),
        Job::Read => (None, false, false),
    }
}

struct Watch {
    files: Vec<PathBuf>,
    seen: Vec<Stamp>,
    unreadable: bool,
    opened: bool,
    ticks: u32,
}

const GRACE: u32 = 5;

fn stamps(files: &[PathBuf]) -> Vec<Stamp> {
    files.iter().map(|file| Stamp::of(file)).collect()
}

fn run(receiver: &Receiver<Job>) {
    let mut watching: Option<Watch> = None;

    loop {
        let job = if watching.is_some() {
            match receiver.recv_timeout(POLL) {
                Ok(job) => job,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    watching = watching.take().and_then(tick);
                    continue;
                }
            }
        } else {
            match receiver.recv() {
                Ok(job) => job,
                Err(_) => return,
            }
        };

        let watch = run_job(job);
        watching = (Settings::read().page == PAGE).then_some(watch);
    }
}

fn tick(mut watch: Watch) -> Option<Watch> {
    if Settings::read().page != PAGE {
        return None;
    }

    if kanade_runtime::window_open(WINDOW) {
        watch.opened = true;
    } else if watch.opened || watch.ticks >= GRACE {
        Settings::write().umbriel.discard();
        return None;
    } else {
        watch.ticks += 1;
    }

    if !needs_read(&watch) {
        return Some(watch);
    }

    let mut fresh = run_job(Job::Read);
    fresh.opened = watch.opened;
    fresh.ticks = watch.ticks;

    Some(fresh)
}

fn needs_read(watch: &Watch) -> bool {
    watch.unreadable || stamps(&watch.files) != watch.seen
}

fn run_job(job: Job) -> Watch {
    let (done, files, config) = work(job);
    let unreadable = done.read.unreadable.is_some();
    let seen = vec![config];

    Settings::write().umbriel.done(done);
    if Settings::read().page == PAGE {
        super::outputs::refresh();
    }

    Watch {
        files,
        seen,
        opened: kanade_runtime::window_open(WINDOW),
        ticks: 0,
        unreadable,
    }
}

fn work(job: Job) -> (Done, Vec<PathBuf>, Stamp) {
    let (row, undo, save) = row_of(&job);
    let setup = umbriel_config::target(None).and_then(|file| Ok((file, umbriel_config::state()?)));
    let (file, state) = match setup {
        Ok(setup) => setup,
        Err(why) => {
            return (
                Done {
                    row,
                    undo,
                    save,
                    outcome: (!matches!(job, Job::Read)).then(|| Err(why.clone())),
                    reload_error: None,
                    written: false,
                    after: None,
                    stamp: Stamp(None),
                    read: Read {
                        unreadable: Some(why),
                        ..Read::default()
                    },
                },
                vec![PathBuf::new()],
                Stamp(None),
            );
        }
    };
    let editor = Editor {
        file: file.clone(),
        state,
        validate: &umbriel_config::validate_umbriel,
        now_ms: umbriel_config::now_ms,
    };

    let before = Stamp::of(&file);
    let outcome = match &job {
        Job::Read => None,
        Job::CreateDefault => Some(
            editor
                .create_default()
                .map(|()| String::from("created default configuration")),
        ),
        Job::Save { changes, rebinds } => {
            let changes: Vec<(&str, Option<&str>)> = changes
                .iter()
                .map(|(path, value)| (*path, value.as_deref()))
                .collect();
            Some(editor.apply_with_rebinds(&changes, rebinds))
        }
        Job::ApplyRule { id } => Some(editor.apply_rule(id)),
        Job::RemoveRule { id } => Some(editor.remove_rule(id)),
        Job::Undo { after } => Some(editor.undo_only(after.as_deref())),
    };
    let after = Stamp::of(&file);
    // Persistence succeeded even when the compositor cannot reload. Complete the staged
    // operation and preserve Undo, while reporting that the live config may still be old.
    let reload_error = if outcome.as_ref().is_some_and(Result::is_ok) && before != after {
        crate::settings::outputs::umbriel::reload()
            .err()
            .map(|why| format!("Config written, but Umbriel reload failed: {why}"))
    } else {
        None
    };
    let read = read_all(&editor);
    let files = vec![file];

    (
        Done {
            row,
            undo,
            save,
            outcome,
            reload_error,
            written: before != after,
            after: if before != after {
                editor.last_change_hash().ok()
            } else {
                None
            },
            stamp: after,
            read,
        },
        files,
        after,
    )
}

fn read_all(editor: &Editor) -> Read {
    let installed = umbriel_config::is_installed();
    let config_missing = !editor.file.exists();
    let not_editable = if config_missing {
        None
    } else {
        editor.editable().err()
    };

    let mut read = Read {
        installed,
        config_missing,
        not_editable,
        ..Read::default()
    };

    if !config_missing && let Err(why) = editor.check() {
        read.unreadable = Some(format!("Umbriel's config cannot be read: {why}"));
        return read;
    }

    let options = editor.options();
    for item in fields() {
        read.values.insert(item.path, options.read(item.path));
    }

    (read.rules, read.blur) = editor.rules_with_blur().unwrap_or_default();
    read.bindings = editor.list_bindings().unwrap_or_default();

    read
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_lookup_and_paths() {
        let item = item("layout.gap").unwrap();
        assert_eq!(item.label, "Gap");
        assert_eq!(item.paths(), vec!["layout.gap"]);
    }

    #[test]
    fn native_presets_stage_independent_edits_and_leave_other_settings_alone() {
        for preset in AnimationPreset::ALL {
            let mut state = State {
                loaded: true,
                ..State::default()
            };
            state.stage_preset(preset);
            assert!(state.matches_preset(preset));
            for (path, value) in preset_values(preset) {
                match (&item(path).unwrap().control, value) {
                    (Control::Number(spec), Current::Number(n)) => {
                        assert!((spec.least..=spec.most).contains(&n))
                    }
                    (Control::Choice { options, .. }, Current::Text(style)) => {
                        assert!(options.names.contains(&style.as_str()))
                    }
                    (Control::Text { .. }, Current::Text(curve)) => assert_eq!(curve, "easeout"),
                    _ => panic!("wrong preset type for {path}"),
                }
            }
            let path = "animation.workspaces.duration_ms";
            state.stage(path, vec![(path, Some("320".into()))]);
            assert!(!state.matches_preset(preset));
            let (changes, _) = state.flush().unwrap();
            assert_eq!(changes.len(), 9);
            let mut config = String::from(
                "[animation]\nduration_ms = 100\n[animation.workspaces]\ncurve = \"spring:1,900\"\n",
            );
            for (key, value) in changes {
                config = umbriel_config::edit::set(&config, key, &value.unwrap())
                    .unwrap()
                    .unwrap();
            }
            assert_eq!(umbriel_config::edit::get(&config, path).unwrap(), "320");
            assert_eq!(
                umbriel_config::edit::get(&config, "animation.duration_ms").unwrap(),
                "100"
            );
            assert_eq!(
                umbriel_config::edit::get(&config, "animation.workspaces.curve").unwrap(),
                "\"easeout\""
            );
        }
    }

    #[test]
    fn native_presets_refuse_partial_updates_and_swipes_discard_independently() {
        let mut state = State {
            loaded: true,
            ..State::default()
        };
        let up = "input.touchpad.gestures.three_finger.up";
        let down = "input.touchpad.gestures.three_finger.down";
        state.stage(up, vec![(up, Some("\"overview\"".into()))]);
        state.busy.push("animation.windows_in.scale");
        state.stage_preset(AnimationPreset::Quick);
        assert_eq!(state.staged.len(), 1);
        assert_eq!(
            state.current(item(up).unwrap()),
            Current::Text("overview".into())
        );
        assert_eq!(
            state.current(item(down).unwrap()),
            Current::Text("workspaces".into())
        );
        state.busy.clear();
        state.stage_preset(AnimationPreset::Smooth);
        state.discard();
        assert!(!state.has_staged());
        assert!(!state.matches_preset(AnimationPreset::Smooth));
        assert_eq!(
            state.current(item(up).unwrap()),
            Current::Text("workspaces".into())
        );
    }

    #[test]
    fn state_staging_and_discard() {
        let mut state = State {
            loaded: true,
            ..State::default()
        };

        assert!(!state.has_staged());
        state.stage("layout.gap", vec![("layout.gap", Some(String::from("16")))]);
        assert!(state.has_staged());
        assert_eq!(
            state.status().unwrap(),
            (String::from("1 unsaved change"), true)
        );

        let (flushed, rebinds) = state.flush().unwrap();
        assert_eq!(flushed.len(), 1);
        assert!(rebinds.is_empty());
        assert_eq!(flushed[0], ("layout.gap", Some(String::from("16"))));
        assert!(state.is_saving());

        state.discard();
        assert!(!state.has_staged());
        assert!(!state.is_saving());
    }

    #[test]
    fn written_save_keeps_undo_when_reload_fails() {
        let mut state = State::default();
        state.stage("layout.gap", vec![("layout.gap", Some(String::from("16")))]);
        state.flush().unwrap();
        state.done(Done {
            row: None,
            undo: false,
            save: true,
            outcome: Some(Ok(String::from("gap = 16"))),
            reload_error: Some(String::from("Config written, but Umbriel reload failed")),
            written: true,
            after: Some(String::from("saved-hash")),
            stamp: Stamp(None),
            read: Read::default(),
        });
        assert!(!state.has_staged());
        assert!(!state.is_saving());
        assert!(state.undoable);
        assert_eq!(state.undo_after.as_deref(), Some("saved-hash"));
        assert!(state.footer.as_deref().unwrap().contains("reload failed"));
    }

    #[test]
    fn format_number_formatting() {
        assert_eq!(format_number(8.0, 0), "8");
        assert_eq!(format_number(0.5, 2), "0.5");
        assert_eq!(format_number(0.0, 0), "0");
        assert_eq!(format_number(-0.0, 0), "0");
    }

    #[test]
    fn unquote_strings() {
        assert_eq!(unquote("\"scrolling\""), "scrolling");
        assert_eq!(unquote("'scrolling'"), "scrolling");
        assert_eq!(unquote("[0.333, 0.5]"), "[0.333, 0.5]");
    }
}
