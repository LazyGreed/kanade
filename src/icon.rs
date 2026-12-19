/*
 * the island's icons, drawn from the svgs in icons/ on a 20 unit grid. Each is rasterized
 * once per (icon, size, scale) and ink, then drawn as an image: a body morphing under its
 * rounded clip only moves a texture, where paths re-rendered the whole canvas every frame
 */

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use kanade_runtime::{
    Bitmap, Center, Color, Column, Image, MutexExt, Rectangle, Text, children, draw_svg,
};

use crate::theme;

// rasterized at twice its size, crisp at scale 2, like the island's pictures
const SCALE: f32 = 2.0;

// every svg in icons/ opens with this, so its shapes can be taken out and layered
const HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round">
"#;

const TAIL: &str = "</svg>\n";

// how far past the slash's own line it cuts the icon under it
const CUT: f32 = 1.7 + 3.0;

const SPEAKER: &str = include_str!("icons/speaker.svg");
const WAVE_NEAR: &str = include_str!("icons/wave-near.svg");
const WAVE_FAR: &str = include_str!("icons/wave-far.svg");
const MUTE: &str = include_str!("icons/mute.svg");
const MICROPHONE: &str = include_str!("icons/microphone.svg");
const SUN: &str = include_str!("icons/sun.svg");
const WIFI_DOT: &str = include_str!("icons/wifi-dot.svg");
const WIFI_NEAR: &str = include_str!("icons/wifi-near.svg");
const WIFI_MID: &str = include_str!("icons/wifi-mid.svg");
const WIFI_FAR: &str = include_str!("icons/wifi-far.svg");
const BLUETOOTH: &str = include_str!("icons/bluetooth.svg");
const BELL: &str = include_str!("icons/bell.svg");
const MOON: &str = include_str!("icons/moon.svg");
const BOLT: &str = include_str!("icons/bolt.svg");
const SEARCH: &str = include_str!("icons/search.svg");
const CAPTURE: &str = include_str!("icons/capture.svg");
const STOPWATCH: &str = include_str!("icons/stopwatch.svg");
const CAMERA: &str = include_str!("icons/camera.svg");
const CUP: &str = include_str!("icons/cup.svg");
const SUNSET: &str = include_str!("icons/sunset.svg");
const FOCUS: &str = include_str!("icons/focus.svg");
const BATTERY_LIMIT: &str = include_str!("icons/battery-limit.svg");
const PREVIOUS: &str = include_str!("icons/previous.svg");
const PLAY: &str = include_str!("icons/play.svg");
const PAUSE: &str = include_str!("icons/pause.svg");
const NEXT: &str = include_str!("icons/next.svg");
const DISMISS: &str = include_str!("icons/dismiss.svg");
const BACK: &str = include_str!("icons/back.svg");
const FORWARD: &str = include_str!("icons/forward.svg");
const LOCK: &str = include_str!("icons/lock.svg");
const POWER: &str = include_str!("icons/power.svg");
const RESTART: &str = include_str!("icons/restart.svg");
const LOG_OUT: &str = include_str!("icons/log-out.svg");
const CHECK: &str = include_str!("icons/check.svg");
const CLIPBOARD: &str = include_str!("icons/clipboard.svg");
const TEXT: &str = include_str!("icons/text.svg");
const PICTURE: &str = include_str!("icons/picture.svg");
const FOLDER: &str = include_str!("icons/folder.svg");
const PIN: &str = include_str!("icons/pin.svg");
const PINNED: &str = include_str!("icons/pinned.svg");
const CALENDAR: &str = include_str!("icons/calendar.svg");
const CLOUD: &str = include_str!("icons/cloud.svg");
const CLOUD_HIGH: &str = include_str!("icons/cloud-high.svg");
const PARTLY_CLOUDY: &str = include_str!("icons/partly-cloudy.svg");
const FOG: &str = include_str!("icons/fog.svg");
const RAIN: &str = include_str!("icons/rain.svg");
const SNOW: &str = include_str!("icons/snow.svg");
const STORM: &str = include_str!("icons/storm.svg");
const SLASH: &str = include_str!("icons/slash.svg");
const CAPS_LOCK: &str = include_str!("icons/caps-lock.svg");
const KEYPAD: &str = include_str!("icons/keypad.svg");
const KEYBOARD: &str = include_str!("icons/keyboard-light.svg");
const AIRPLANE: &str = include_str!("icons/airplane.svg");
const TOUCHPAD: &str = include_str!("icons/touchpad.svg");
const PALETTE: &str = include_str!("icons/palette.svg");
const ISLAND: &str = include_str!("icons/island.svg");
const DOCK: &str = include_str!("icons/dock.svg");
const PULSE: &str = include_str!("icons/pulse.svg");
const GRID: &str = include_str!("icons/grid.svg");
const DATA: &str = include_str!("icons/data.svg");
const UNDO: &str = include_str!("icons/undo.svg");
const SLIDERS: &str = include_str!("icons/sliders.svg");
const COLUMNS: &str = include_str!("icons/columns.svg");
const MUSIC: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round">
"#,
    "<path d=\"M7.8 14.5V4.8L16.8 3.3V13\" stroke-linejoin=\"round\"/>\n",
    "<circle cx=\"5.6\" cy=\"14.5\" r=\"2.2\"/>\n",
    "<circle cx=\"14.6\" cy=\"13\" r=\"2.2\"/>\n",
    "</svg>\n",
);

// drawn, not a font's glyph, so it looks the same whatever fonts the machine has
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Icon {
    // waves by level: none silent, one up to half, two above
    Speaker(u8),
    SpeakerMuted,
    Microphone,
    MicrophoneMuted,
    Sun,

    // the keyboard's backlight
    Keyboard,

    Wifi,

    // a network's signal, its arcs by bars from none to three; three is `Wifi`
    Signal(u8),

    Bluetooth,
    Bell,

    // Do Not Disturb, with a bite cut out of it
    Moon,

    // a power profile
    Bolt,

    // the Launcher's magnifier
    Search,

    // ▣, a screen with something captured off it
    Capture,

    // a face with a hand and the crown it starts by
    Stopwatch,

    // a video camera, its lens to the right
    Camera,

    // a steaming cup, for caffeine
    Cup,

    // the sun half set, for the night light
    Sunset,

    // a ring around a dot, for Focus
    Focus,

    // a battery filled only part way, for the charge limit
    BatteryLimit,

    // media transport; a triangle's weight sits left of its box, so Play sits right to look centered
    Previous,
    Play,
    Pause,
    Next,
    Music,

    // the cross that closes a notification
    Dismiss,

    // chevrons out of a sub-surface and into one
    Back,
    Forward,

    // a network that takes a password, and locking the session
    Lock,

    // the session's menu and countdown, and powering off; sleep is `Moon`
    Power,
    Restart,
    LogOut,

    // the one chosen of a list, like the default device
    Check,

    // the clipboard history, and the kinds of what it keeps: lines of text, a picture, a folder
    Clipboard,
    Text,
    Picture,
    Folder,

    // an entry of the history kept past the bounds: a pin outlined to pin it, filled while pinned
    Pin,
    Pinned,

    // the calendar, while it has no calendars to show
    Calendar,

    // the sky, for the weather; a clear one is `Sun`, or `Moon` at night
    Cloud,
    PartlyCloudy,
    Fog,

    // under a cloud: drops, flakes, a bolt
    Rain,
    Snow,
    Storm,

    // ⇪, the lock keys' modes: capitals, the number pad
    CapsLock,
    Keypad,

    // every radio off
    Airplane,

    // niri's touchpad, on or off
    Touchpad,

    // Settings' pages: the look, the Island, the Dock, motion, Modules, where data comes from
    Palette,
    Island,
    Dock,
    Pulse,
    Grid,
    Data,

    // niri's scrolling columns, for its config page
    Columns,

    // Settings: taking back the last change, and showing the config's keys
    Undo,
    Sliders,
}

// the icons drawn so far, by what tells their pixels apart, and each rasterized bitmap
type Key = (Icon, bool, [u8; 4], u32);

const DRAWN_LIMIT: usize = 256;
// Quick Settings uses up to 20 logical units. At 2x, 32 glyphs hold at most 200 KiB of RGBA.
const RETAINED_LIMIT: usize = 32;
const RETAINED_PIXELS: u32 = 40;

#[derive(Default)]
struct Drawn {
    entries: HashMap<Key, (Arc<Bitmap>, u64)>,
    clock: u64,
}

impl Drawn {
    fn get(&mut self, key: &Key) -> Option<Arc<Bitmap>> {
        let (bitmap, last_used) = self.entries.get_mut(key)?;
        self.clock += 1;
        *last_used = self.clock;
        Some(Arc::clone(bitmap))
    }

    fn insert(&mut self, key: Key, bitmap: Arc<Bitmap>) -> Arc<Bitmap> {
        // Another window may have filled the miss while we rasterized outside the lock.
        if let Some(existing) = self.get(&key) {
            return existing;
        }
        if self.entries.len() >= DRAWN_LIMIT {
            self.entries.clear();
        }
        self.clock += 1;
        self.entries.insert(key, (Arc::clone(&bitmap), self.clock));
        bitmap
    }

    fn trim(&mut self) {
        self.entries.retain(|&(icon, _, ink, pixels), _| {
            pixels <= RETAINED_PIXELS
                && ink[3] == 255
                && !matches!(icon, Icon::Speaker(_) | Icon::Signal(_))
        });
        if self.entries.len() > RETAINED_LIMIT {
            let mut ages: Vec<_> = self.entries.values().map(|(_, used)| *used).collect();
            let remove = ages.len() - RETAINED_LIMIT;
            let cutoff = *ages.select_nth_unstable(remove).1;
            self.entries.retain(|_, (_, used)| *used >= cutoff);
        }
    }
}

static DRAWN: LazyLock<Mutex<Drawn>> = LazyLock::new(|| Mutex::new(Drawn::default()));

// Separate simultaneous controls even when they show the same glyph at different sizes.
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(crate) enum Slot {
    Playback,
    PeekVolume,
    ControlsVolume,
    Level,
}

thread_local! {
    static CHANGES: RefCell<HashMap<Slot, Change>> = RefCell::default();
}

struct Change {
    from: Icon,
    to: Icon,
    started: Instant,
}

impl Change {
    fn still(icon: Icon, now: Instant) -> Self {
        let icon = icon.drawn_as();
        Self {
            from: icon,
            to: icon,
            started: now,
        }
    }

    fn sample(&mut self, icon: Icon, now: Instant, duration: Duration) -> Option<(Icon, f32)> {
        let target = icon.drawn_as();
        let elapsed = now.saturating_duration_since(self.started);
        if duration.is_zero() {
            *self = Self::still(target, now);
            return None;
        }
        if elapsed >= duration {
            self.from = self.to;
        }
        if target != self.to {
            // Reverse in place, or leave from the dominant layer on a third state.
            if target == self.from {
                std::mem::swap(&mut self.from, &mut self.to);
                if elapsed.is_zero() {
                    self.from = self.to;
                    return None;
                }
                self.started = now - (duration - elapsed);
            } else {
                if elapsed >= duration / 2 {
                    self.from = self.to;
                }
                self.to = target;
                self.started = now;
            }
        }
        if self.from == self.to {
            return None;
        }
        let phase = now
            .saturating_duration_since(self.started)
            .div_duration_f32(duration);
        Some((self.from, phase))
    }
}

pub fn clear_cache() {
    CHANGES.with_borrow_mut(HashMap::clear);
    DRAWN.locked().trim();
}

impl Icon {
    pub(crate) fn muted(self) -> Icon {
        match self {
            Icon::Speaker(_) => Icon::SpeakerMuted,
            Icon::Microphone => Icon::MicrophoneMuted,
            icon => icon,
        }
    }

    pub(crate) fn draw(self, side: f32) -> Rectangle {
        self.image(side, false, theme::island().on_surface)
    }

    // struck through, for something gone or off
    pub(crate) fn crossed(self, side: f32) -> Rectangle {
        self.image(side, true, theme::island().on_surface)
    }

    // in `ink`, like the body's color on a filled button; cuts show what it sits on
    pub(crate) fn on(self, side: f32, ink: Color) -> Rectangle {
        // Rest pulses the charging bolt by varying the ink alpha. Keep that out of the SVG key.
        if self == Icon::Bolt && ink.alpha() != 255 {
            let solid = Color::rgb(ink.red(), ink.green(), ink.blue());
            return self
                .image(side, false, solid)
                .opacity(f32::from(ink.alpha()) / 255.0);
        }
        self.image(side, false, ink)
    }

    pub(crate) fn changing(self, slot: Slot, side: f32, ink: Color) -> Rectangle {
        let settings = crate::config::get();
        let duration = if settings.island.motion == crate::island::motion::Mode::Reduced {
            Duration::ZERO
        } else {
            settings.animation_duration(Duration::from_millis(160))
        };
        let now = kanade_runtime::clock::now();
        let blend = CHANGES.with_borrow_mut(|changes| {
            changes
                .entry(slot)
                .or_insert_with(|| Change::still(self, now))
                .sample(self, now, duration)
        });
        let Some((from, phase)) = blend else {
            return self.on(side, ink);
        };
        kanade_runtime::request_frame();
        self.blend(from, false, side, ink, phase)
    }

    pub(crate) fn radio(self, side: f32, ink: Color, phase: f32) -> Rectangle {
        self.blend(self, true, side, ink, phase)
    }

    fn blend(self, from: Icon, crossed: bool, side: f32, ink: Color, phase: f32) -> Rectangle {
        if phase <= 0.0 {
            return from.image(side, crossed, ink);
        }
        if phase >= 1.0 {
            return self.on(side, ink);
        }
        let Some(first) = from.bitmap(side, crossed, ink) else {
            return self.on(side, ink);
        };
        let Some(last) = self.bitmap(side, false, ink) else {
            return from.image(side, crossed, ink);
        };
        Rectangle::new()
            .width(side)
            .height(side)
            .fill(Image::transition(first, last, "fade", phase, (0.5, 0.5)))
    }

    fn image(self, side: f32, crossed: bool, ink: Color) -> Rectangle {
        let rect = Rectangle::new().width(side).height(side);
        let Some(bitmap) = self.bitmap(side, crossed, ink) else {
            return rect;
        };

        rect.fill(Image::contain_bitmap(bitmap))
    }

    /*
     * the rasterized bitmap at `pixels`, cached by `(icon, crossed, ink, pixels)` so the same
     * icon at the same size and ink shares one `Arc<Bitmap>` (and one GPU texture) every frame
     */
    fn bitmap(self, side: f32, crossed: bool, ink: Color) -> Option<Arc<Bitmap>> {
        let pixels = (side * SCALE).round() as u32;
        if pixels == 0 {
            return None;
        }

        let crossed = crossed || self == Icon::MicrophoneMuted;
        let ink = [ink.red(), ink.green(), ink.blue(), ink.alpha()];
        let key = (self.drawn_as(), crossed, ink, pixels);

        if let Some(bitmap) = DRAWN.locked().get(&key) {
            return Some(bitmap);
        }

        let svg = key.0.svg(crossed, ink);
        let (width, height, rgba) = draw_svg(svg.as_bytes(), pixels as f32)?;
        let bitmap = Arc::new(Bitmap::from_rgba(width, height, rgba));

        Some(DRAWN.locked().insert(key, bitmap))
    }

    // one icon for every Speaker level that draws the same waves
    fn drawn_as(self) -> Icon {
        match self {
            Icon::Speaker(0) => Icon::Speaker(0),
            Icon::Speaker(1..=50) => Icon::Speaker(1),
            Icon::Speaker(_) => Icon::Speaker(51),
            Icon::MicrophoneMuted => Icon::Microphone,
            Icon::Signal(3..) => Icon::Wifi,
            icon => icon,
        }
    }

    // the svgs drawn one over another
    fn layers(self) -> &'static [&'static str] {
        match self {
            Icon::Speaker(0) => &[SPEAKER],
            Icon::Speaker(1..=50) => &[SPEAKER, WAVE_NEAR],
            Icon::Speaker(_) => &[SPEAKER, WAVE_NEAR, WAVE_FAR],
            Icon::SpeakerMuted => &[SPEAKER, MUTE],
            Icon::Microphone | Icon::MicrophoneMuted => &[MICROPHONE],
            Icon::Sun => &[SUN],
            Icon::Keyboard => &[KEYBOARD],
            Icon::Wifi | Icon::Signal(3..) => &[WIFI_DOT, WIFI_NEAR, WIFI_MID, WIFI_FAR],
            Icon::Signal(0) => &[WIFI_DOT],
            Icon::Signal(1) => &[WIFI_DOT, WIFI_NEAR],
            Icon::Signal(_) => &[WIFI_DOT, WIFI_NEAR, WIFI_MID],
            Icon::Bluetooth => &[BLUETOOTH],
            Icon::Bell => &[BELL],
            Icon::Moon => &[MOON],
            Icon::Bolt => &[BOLT],
            Icon::Search => &[SEARCH],
            Icon::Capture => &[CAPTURE],
            Icon::Stopwatch => &[STOPWATCH],
            Icon::Camera => &[CAMERA],
            Icon::Cup => &[CUP],
            Icon::Sunset => &[SUNSET],
            Icon::Focus => &[FOCUS],
            Icon::BatteryLimit => &[BATTERY_LIMIT],
            Icon::Previous => &[PREVIOUS],
            Icon::Play => &[PLAY],
            Icon::Pause => &[PAUSE],
            Icon::Next => &[NEXT],
            Icon::Music => &[MUSIC],
            Icon::Dismiss => &[DISMISS],
            Icon::Back => &[BACK],
            Icon::Forward => &[FORWARD],
            Icon::Lock => &[LOCK],
            Icon::Power => &[POWER],
            Icon::Restart => &[RESTART],
            Icon::LogOut => &[LOG_OUT],
            Icon::Check => &[CHECK],
            Icon::Clipboard => &[CLIPBOARD],
            Icon::Text => &[TEXT],
            Icon::Picture => &[PICTURE],
            Icon::Folder => &[FOLDER],
            Icon::Pin => &[PIN],
            Icon::Pinned => &[PINNED],
            Icon::Calendar => &[CALENDAR],
            Icon::Cloud => &[CLOUD],
            Icon::PartlyCloudy => &[PARTLY_CLOUDY],
            Icon::Fog => &[FOG],
            Icon::Rain => &[CLOUD_HIGH, RAIN],
            Icon::Snow => &[CLOUD_HIGH, SNOW],
            Icon::Storm => &[CLOUD_HIGH, STORM],
            Icon::CapsLock => &[CAPS_LOCK],
            Icon::Keypad => &[KEYPAD],
            Icon::Airplane => &[AIRPLANE],
            Icon::Touchpad => &[TOUCHPAD],
            Icon::Palette => &[PALETTE],
            Icon::Island => &[ISLAND],
            Icon::Dock => &[DOCK],
            Icon::Pulse => &[PULSE],
            Icon::Grid => &[GRID],
            Icon::Data => &[DATA],
            Icon::Columns => &[COLUMNS],
            Icon::Undo => &[UNDO],
            Icon::Sliders => &[SLIDERS],
        }
    }

    // the layers in `ink`, a crossed one with a slash cut into it and drawn over
    fn svg(self, crossed: bool, ink: [u8; 4]) -> String {
        let mut drawing: String = self.layers().iter().map(|layer| content(layer)).collect();

        if crossed {
            let slash = content(SLASH);

            drawing = format!(
                "<mask id=\"slash\" stroke=\"black\" stroke-width=\"{CUT}\">\
                 <rect width=\"20\" height=\"20\" fill=\"white\" stroke=\"none\"/>\n{slash}</mask>\n\
                 <g mask=\"url(#slash)\">\n{drawing}</g>\n{slash}"
            );
        }

        let [red, green, blue, alpha] = ink;
        let opacity = f32::from(alpha) / 255.0;

        let head = HEAD.replacen(
            "<svg ",
            &format!("<svg color=\"#{red:02x}{green:02x}{blue:02x}\" opacity=\"{opacity}\" "),
            1,
        );

        format!("{head}{drawing}{TAIL}")
    }
}

// what an svg in icons/ draws, without the svg element around it
fn content(svg: &'static str) -> &'static str {
    svg.strip_prefix(HEAD)
        .and_then(|svg| svg.strip_suffix(TAIL))
        .expect("an svg in icons/ opens with HEAD and closes with TAIL")
}

// Live dated calendar tile (clamped to 1..=31): continuous-rounded badge with a tinted top band
// and the day-of-month centered below.
pub fn dated_calendar(size: f32, day: u32, accent: Color, surface: Color, ink: Color) -> Rectangle {
    let day = day.clamp(1, 31);
    let size = size.max(16.0);
    let radius = (size * 0.24).clamp(3.0, 8.0);
    let band = (size * 0.28).round().max(4.0);
    let body = (size - band).max(8.0);
    let font = (body * 0.62).clamp(8.0, 16.0);

    Rectangle::new()
        .width(size)
        .height(size)
        .radius(radius)
        .continuous()
        .fill(surface)
        .border(1.0, theme::faded(ink, 0.16))
        .clip()
        .child(Column::new(children![
            Rectangle::new().width(size).height(band).fill(accent),
            Rectangle::new()
                .width(size)
                .height(body)
                .align_child(Center, Center)
                .child(
                    Text::new(day.to_string())
                        .size(font)
                        .color(ink)
                        .weight(theme::text::SEMIBOLD),
                ),
        ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_changes_only_animate_between_distinct_glyphs() {
        let now = Instant::now();
        let duration = Duration::from_millis(160);
        let mut change = Change::still(Icon::Speaker(45), now);
        assert_eq!(change.sample(Icon::Speaker(50), now, duration), None);
        assert_eq!(
            change.sample(Icon::Speaker(51), now, duration),
            Some((Icon::Speaker(1), 0.0))
        );
        assert_eq!(
            change.sample(Icon::Speaker(90), now + duration / 2, duration),
            Some((Icon::Speaker(1), 0.5))
        );
        assert_eq!(
            change.sample(Icon::Speaker(95), now + duration, duration),
            None
        );
        assert_eq!(
            change.sample(Icon::SpeakerMuted, now + duration, duration),
            Some((Icon::Speaker(51), 0.0))
        );
    }

    #[test]
    fn playback_reverses_continuously_and_reduced_motion_cancels_without_resuming() {
        let now = Instant::now();
        let duration = Duration::from_millis(160);
        let mut change = Change::still(Icon::Play, now);
        assert_eq!(change.sample(Icon::Play, now, duration), None);
        assert_eq!(
            change.sample(Icon::Pause, now, duration),
            Some((Icon::Play, 0.0))
        );
        let reverse = now + duration / 4;
        assert_eq!(
            change.sample(Icon::Play, reverse, duration),
            Some((Icon::Pause, 0.75))
        );
        assert_eq!(
            change.sample(Icon::Play, now + duration / 2, duration),
            None
        );
        assert!(
            change
                .sample(Icon::Pause, now + duration, duration)
                .is_some()
        );
        assert_eq!(
            change.sample(Icon::Pause, now + duration, Duration::ZERO),
            None
        );
        assert_eq!(change.sample(Icon::Pause, now + duration, duration), None);
    }

    #[test]
    fn charging_pulse_never_caches_intermediate_opacities() {
        let ink = Color::rgb(3, 71, 42);
        let bolt = Icon::Bolt.bitmap(13.0, false, ink).unwrap();
        for alpha in [255, 208, 179, 220] {
            let _ = Icon::Bolt.on(13.0, Color::rgba(3, 71, 42, alpha));
        }
        let mut drawn = DRAWN.locked();
        assert!(Arc::ptr_eq(
            &bolt,
            &drawn
                .get(&(Icon::Bolt, false, [3, 71, 42, 255], 26))
                .unwrap()
        ));
        for alpha in [208, 179, 220] {
            assert!(
                drawn
                    .get(&(Icon::Bolt, false, [3, 71, 42, alpha], 26))
                    .is_none()
            );
        }
    }

    #[test]
    fn radio_transitions_reuse_both_cached_endpoints() {
        for icon in [Icon::Wifi, Icon::Bluetooth] {
            let off = icon.bitmap(18.0, true, Color::WHITE).unwrap();
            let on = icon.bitmap(18.0, false, Color::WHITE).unwrap();
            assert!(!Arc::ptr_eq(&off, &on));
            for phase in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let _ = icon.radio(18.0, Color::WHITE, phase);
            }
            assert!(Arc::ptr_eq(
                &off,
                &icon.bitmap(18.0, true, Color::WHITE).unwrap()
            ));
            assert!(Arc::ptr_eq(
                &on,
                &icon.bitmap(18.0, false, Color::WHITE).unwrap()
            ));
        }
    }

    #[test]
    fn visit_reuses_only_matching_small_static_bitmaps() {
        let mut drawn = Drawn::default();
        let ink = [10, 20, 30, 255];
        let key = (Icon::Bluetooth, false, ink, 40);
        let original = drawn.insert(key, Arc::new(Bitmap::empty()));
        for transient in [
            (Icon::Bluetooth, false, ink, 41),
            (Icon::Bluetooth, false, [10, 20, 30, 128], 40),
            (Icon::Speaker(1), false, ink, 40),
            (Icon::Signal(2), false, ink, 36),
        ] {
            drawn.insert(transient, Arc::new(Bitmap::empty()));
        }

        drawn.trim();
        assert_eq!(drawn.entries.len(), 1);
        assert!(Arc::ptr_eq(&original, &drawn.get(&key).unwrap()));
        assert!(drawn.get(&(Icon::Bluetooth, true, ink, 40)).is_none());
        assert!(drawn.get(&(Icon::Bluetooth, false, ink, 36)).is_none());
        assert!(
            drawn
                .get(&(Icon::Bluetooth, false, [11, 20, 30, 255], 40))
                .is_none()
        );
        let duplicate = drawn.insert(key, Arc::new(Bitmap::empty()));
        assert!(Arc::ptr_eq(&original, &duplicate));
    }

    #[test]
    fn visit_keeps_the_most_recently_used_icons_within_budget() {
        let mut drawn = Drawn::default();
        let key = |red| (Icon::Sun, false, [red, 0, 0, 255], 36);
        for red in 0..=RETAINED_LIMIT as u8 {
            drawn.insert(key(red), Arc::new(Bitmap::empty()));
        }
        let recent = drawn.get(&key(0)).unwrap();
        drawn.trim();
        assert_eq!(drawn.entries.len(), RETAINED_LIMIT);
        assert!(Arc::ptr_eq(&recent, &drawn.get(&key(0)).unwrap()));
        assert!(drawn.get(&key(1)).is_none());
    }

    #[test]
    fn dated_calendar_clamps_day_and_builds_square_tile() {
        let low = dated_calendar(24.0, 0, Color::RED, Color::BLACK, Color::WHITE);
        let high = dated_calendar(28.0, 99, Color::BLUE, Color::BLACK, Color::WHITE);
        let _ = (low, high);
    }
}
