//! The shell's design tokens: colors, type, radii, spacing and the dot matrix; motion is the
//! Island's own `island::service::Timings` and `island::motion::REDUCED_FADE`, as `island/` cannot
//! see this file. No component writes a color literal (`src/boundary.rs`).
//!
//! Shell, Settings and app adapters share Mono, fixed Paper colors or wallpaper tints (`tint`).

use std::cell::{OnceCell, RefCell};
use std::ffi::CString;
use std::sync::Arc;

use fontconfig::{FC_FAMILY, FC_STYLE, Fontconfig, Pattern};
use kanade_runtime::{App, Color};

use crate::config::{Appearance, Config};
use crate::look::{Accent, Corners, Finish, Profile, Tone, ToneMode};

const BLACK: Color = Color::BLACK;
const WHITE: Color = Color::WHITE;

mod surface;
mod transition;

pub(crate) use surface::effects as pane_effects;

struct Frame {
    name: String,
    config: Arc<Config>,
    roles: OnceCell<ThemeRoles>,
}

thread_local! {
    static OUTPUT: RefCell<Option<Frame>> = const { RefCell::new(None) };
}

// Keep the monitor's palette and shape together for the duration of one window build.
pub(crate) struct Output(Option<Frame>);

impl Output {
    #[cfg(test)]
    pub(crate) fn for_test(config: Config) -> Self {
        Self(OUTPUT.replace(Some(Frame {
            name: String::from("test"),
            config: Arc::new(config),
            roles: OnceCell::new(),
        })))
    }

    pub(crate) fn enter(name: &str) -> Self {
        Self(OUTPUT.replace(Some(Frame {
            name: name.to_owned(),
            config: crate::config::on(name),
            roles: OnceCell::new(),
        })))
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        OUTPUT.set(self.0.take());
    }
}

pub(crate) fn with_output_name<T>(f: impl FnOnce(&str) -> T) -> Option<T> {
    OUTPUT.with_borrow(|frame| frame.as_ref().map(|frame| f(&frame.name)))
}

pub(crate) fn current() -> Arc<Config> {
    OUTPUT
        .with_borrow(|frame| frame.as_ref().map(|frame| frame.config.clone()))
        .unwrap_or_else(crate::config::get)
}

pub mod tint;

// colors that mean something, the same in every theme
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SemanticColors {
    // a microphone or camera in use
    pub privacy: Color,

    // the screen being cast or recorded
    pub capture: Color,

    // a warning that waits, like a low battery
    pub warning: Color,

    // critical, like a battery about to die or a critical notification
    pub critical: Color,

    // the black of the lock screen's pill and disc; the Island's body is tinted
    pub island_surface: Color,

    // text and glyphs on the Island
    pub on_island_surface: Color,
}

pub const SEMANTIC: SemanticColors = SemanticColors {
    privacy: Color::rgb(48, 209, 88),
    capture: Color::rgb(255, 176, 32),
    warning: Color::rgb(255, 176, 32),
    critical: Color::rgb(255, 69, 58),
    island_surface: Color::rgb(0, 0, 0),
    on_island_surface: Color::rgb(242, 242, 247),
};

// the signal colors on a light window, where the bright ones fall under 3:1 (dots, glyphs) or 4.5:1 (text)
const SIGNALS_LIGHT: SemanticColors = SemanticColors {
    privacy: Color::rgb(14, 122, 46),
    capture: Color::rgb(143, 82, 0),
    warning: Color::rgb(143, 82, 0),
    critical: Color::rgb(179, 38, 30),
    ..SEMANTIC
};

pub fn signals() -> SemanticColors {
    let config = current();
    if light_tone() {
        SIGNALS_LIGHT
    } else if config.appearance.finish == Finish::Paper {
        SemanticColors {
            critical: Palette::notebook(Tone::Dark).critical,
            ..SEMANTIC
        }
    } else {
        SEMANTIC
    }
}

fn light_tone() -> bool {
    let a = &current().appearance;
    if !a.high_contrast && (a.surface.is_some() || a.ambient != 0) {
        return contrasting_ink(island().surface) == Color::BLACK;
    }
    a.tone == Tone::Light
}

pub fn finish() -> Finish {
    current().appearance.finish
}

// M3-like roles a theme changes
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeRoles {
    // a filled control, like a switch that is on
    pub primary: Color,

    // a glyph on primary
    pub on_primary: Color,

    // the body
    pub surface: Color,

    // high-contrast text on the surface
    pub on_surface: Color,

    // secondary text, like an artist under a title
    pub on_surface_variant: Color,

    // a notification on the surface, a quieter step than a Satellite so text on it keeps its contrast
    pub surface_container: Color,

    // a Satellite or missing cover art, a step above the surface so it reads beside it
    pub surface_container_high: Color,

    // the ring of a pinned Island, quiet enough not to read as an alert
    pub outline: Color,
}

// the roles on a dark surface: white text, and containers a step above it
pub const ISLAND_DARK: ThemeRoles = ThemeRoles {
    primary: SEMANTIC.on_island_surface,
    on_primary: SEMANTIC.island_surface,
    surface: SEMANTIC.island_surface,
    on_surface: SEMANTIC.on_island_surface,
    on_surface_variant: Color::rgba(235, 235, 245, 184),
    surface_container: Color::rgba(255, 255, 255, 22),
    surface_container_high: Color::rgba(255, 255, 255, 38),
    outline: Color::rgba(255, 255, 255, 68),
};

// the roles on a light surface: black text
pub const ISLAND_LIGHT: ThemeRoles = ThemeRoles {
    primary: Color::rgb(28, 28, 30),
    on_primary: Color::rgb(250, 250, 252),
    surface: Color::rgb(246, 246, 250),
    on_surface: Color::rgb(28, 28, 30),
    on_surface_variant: Color::rgba(60, 60, 67, 210),
    surface_container: Color::rgba(0, 0, 0, 14),
    surface_container_high: Color::rgba(0, 0, 0, 26),
    outline: Color::rgba(0, 0, 0, 48),
};

pub fn widget(tone: Tone, neutral: impl Fn(&str) -> Option<Color>) -> ThemeRoles {
    let shade = |step, gray| neutral(step).unwrap_or(Color::rgb(gray, gray, gray));
    let dark = shade("10", 27);
    let light = shade("95", 241);
    let (surface, ink, secondary, container, outline) = match tone {
        Tone::Light => (
            light,
            dark,
            shade("30", 71),
            shade("90", 226),
            shade("80", 198),
        ),
        Tone::Dark => (
            dark,
            light,
            shade("80", 198),
            shade("20", 48),
            shade("40", 94),
        ),
    };
    ThemeRoles {
        primary: ink,
        on_primary: surface,
        surface,
        on_surface: ink,
        on_surface_variant: secondary,
        surface_container: container,
        surface_container_high: container,
        outline,
    }
}

pub fn island() -> ThemeRoles {
    OUTPUT.with_borrow(|frame| {
        let Some(frame) = frame else {
            let a = &crate::config::get().appearance;
            return crate::appearance::active_roles(a, a.tone);
        };
        *frame.roles.get_or_init(|| {
            let a = &frame.config.appearance;
            let target = crate::appearance::active_roles(a, a.tone);
            transition::visible(&frame.name, &frame.config, target)
        })
    })
}

pub(crate) fn paper() -> Option<Palette> {
    let a = &current().appearance;
    (a.finish == Finish::Paper).then(|| {
        let palette = Palette::notebook(a.tone);
        let roles = island();
        if roles == palette.shell() && !a.high_contrast {
            palette
        } else {
            Palette::from_roles(roles, a.tone, a.high_contrast)
        }
    })
}

pub(crate) fn panel_radius(radius: f32) -> f32 {
    let a = &current().appearance;
    corner(a, a.finish, radius)
}

pub(crate) fn body_radius(radius: f32) -> f32 {
    let a = &current().appearance;
    // Notebook's square panel is already the spring target. Keep the animated
    // radius from the pill through to that target, including intermediate frames.
    if a.profile == Profile::Notebook && a.shape == Corners::Square {
        numeric_radius(a).unwrap_or(radius)
    } else {
        corner(a, Finish::Mono, radius)
    }
}

fn numeric_radius(a: &Appearance) -> Option<f32> {
    (a.radius != 0).then_some(a.radius.min(48) as f32)
}

pub(crate) fn tray_radius(automatic: f32) -> f32 {
    numeric_radius(&current().appearance).unwrap_or(automatic)
}

pub(crate) fn corner(a: &Appearance, finish: Finish, radius: f32) -> f32 {
    numeric_radius(a).unwrap_or_else(|| a.shape.radius(finish, radius))
}

pub(crate) fn blur_enabled() -> bool {
    blur_enabled_for(&current().appearance)
}

pub(crate) fn blur_enabled_for(a: &Appearance) -> bool {
    a.blur_enabled && !a.high_contrast
}

pub(crate) fn pane_opacity(a: &Appearance) -> f32 {
    if a.high_contrast {
        1.0
    } else {
        a.opacity.clamp(50, 100) as f32 / 100.0
    }
}

// Settings' mark, from top left to bottom right
pub const SCENE: [Color; 3] = [
    Color::rgb(255, 154, 98),
    Color::rgb(214, 86, 146),
    Color::rgb(86, 72, 178),
];

/*
 * the ANSI hues apps' terminal colors are toned from, as Matugen custom colors harmonized toward
 * the wallpaper; a little warm or cool, so each keeps its hue once Matugen tones it
 */
pub const TERMINAL_HUES: [(&str, &str); 6] = [
    ("red", "#f04040"),
    ("green", "#40c040"),
    ("yellow", "#f0c020"),
    ("blue", "#3080f0"),
    ("magenta", "#d040d0"),
    ("cyan", "#20c0c0"),
];

pub(crate) const KITTY_LIGHT_ANSI_WHITE: &str = "#5f6165";
pub(crate) const KITTY_LIGHT_FG_OVERRIDE: &str = "4.5 ratio";
pub(crate) const BREEZE_NEUTRAL: Color = Color::rgb(246, 116, 0);
pub(crate) const BREEZE_POSITIVE: Color = Color::rgb(39, 174, 96);

// a glyph or a rim over the scene
pub const ON_SCENE: Color = Color::rgb(255, 255, 255);

pub const WALLPAPER_GLOW: Color = Color::rgb(255, 250, 236);

// the plate under a Desk button's glyph: it must be seen on any wallpaper
pub const SCENE_PLATE: Color = Color::rgba(0, 0, 0, 96);

// the plate under a Desk face, dark enough for white text on a bright wallpaper
pub const DESK_BACKING: Color = Color::rgba(0, 0, 0, 132);

/*
 * the pane's shadows: a wide ambient/key shadow lifting it off what is under it, and a tight
 * contact shadow anchoring its edge (alpha 72 and 44), keeping the outer tail below umbriel's
 * blur_ignore_alpha threshold over more of the halo
 */
pub const SHADOW_AMBIENT: Color = Color::rgba(0, 0, 0, 72);
pub const SHADOW_CONTACT: Color = Color::rgba(0, 0, 0, 44);

// the ring of a pinned Island on the tinted ramp: white, so it reads on every hue
pub const TINT_OUTLINE: Color = Color::rgba(255, 255, 255, 74);

const MATTE_EDGE: Color = Color::rgba(0, 0, 0, 0);

// Light Blur retains its wallpaper-tinted outline.
pub const PAPER_OUTLINE: Color = Color::rgba(30, 30, 50, 89);

// frosted glass: macOS-grade inner specular bevel + crisp exterior hairline over blurred backdrops
const GLASS_LIGHT_EDGE: Color = Color::rgba(255, 255, 255, 196);
const GLASS_LIGHT_RIM: Color = Color::rgba(255, 255, 255, 112);
const GLASS_LIGHT_OUTER: Color = Color::rgba(0, 0, 0, 42);
const GLASS_DARK_EDGE: Color = Color::rgba(255, 255, 255, 118);
const GLASS_DARK_RIM: Color = Color::rgba(255, 255, 255, 52);
const GLASS_DARK_OUTER: Color = Color::rgba(0, 0, 0, 108);

// the pane's top light edge, inner bevel rim, and outer hairline border in the finish
pub fn pane_edge() -> Color {
    if current().appearance.high_contrast {
        return MATTE_EDGE;
    }
    match finish() {
        Finish::Mono | Finish::Paper => MATTE_EDGE,
        Finish::Blur if light_tone() => GLASS_LIGHT_EDGE,
        Finish::Blur => GLASS_DARK_EDGE,
    }
}

pub fn pane_rim() -> Color {
    match finish() {
        Finish::Mono => MATTE_EDGE,
        Finish::Blur if light_tone() => GLASS_LIGHT_RIM,
        Finish::Blur => GLASS_DARK_RIM,
        Finish::Paper => island().outline,
    }
}

pub fn pane_outer_border() -> Color {
    match finish() {
        Finish::Mono | Finish::Paper => MATTE_EDGE,
        Finish::Blur if light_tone() => GLASS_LIGHT_OUTER,
        Finish::Blur => GLASS_DARK_OUTER,
    }
}

// what the idle dim grace fades the outputs to before the lock
pub const IDLE_DIM: Color = Color::rgb(0, 0, 0);

// the gesture overlay: a light scrim over the output, and a trail of a soft wide line
// under a bright narrow one, which read on a light and on a dark desktop alike
pub const GESTURE_SCRIM: Color = Color::rgba(0, 0, 0, 56);
pub const GESTURE_GLOW: Color = Color::rgba(110, 170, 255, 70);
pub const GESTURE_CORE: Color = Color::rgb(235, 245, 255);
pub const GESTURE_TEXT: Color = Color::WHITE;

// the region selection overlay: dimmed desktop mask, selection outline and dimension badge
pub const REGION_SCRIM: Color = Color::rgba(0, 0, 0, 75);
pub const REGION_BORDER: Color = Color::WHITE;
pub const REGION_BADGE_BG: Color = Color::rgba(20, 20, 22, 230);
pub const REGION_BADGE_BORDER: Color = Color::rgba(255, 255, 255, 50);
pub const REGION_BADGE_TEXT: Color = Color::WHITE;

// A wallpaper's mean luma cannot bound the contrast of a single glyph.
pub fn lock_scrim(tone: Tone) -> Color {
    match tone {
        Tone::Light => Color::rgba(255, 255, 255, 160),
        Tone::Dark => Color::rgba(0, 0, 0, 160),
    }
}

// Dim the wallpaper independently of the contrast scrim behind lock labels.
pub fn lock_shade(light: Option<f32>, dimmed: bool) -> Color {
    let strength = if dimmed {
        0.45 + 0.15 * light.unwrap_or(0.6)
    } else {
        0.12
    };
    Color::rgba(0, 0, 0, (strength * 255.0).round() as u8)
}

// Short numeric labels can use the system mono fallback without changing the shell font.
pub(crate) fn metadata(text: kanade_runtime::Text) -> kanade_runtime::Text {
    let config = current();
    if config.appearance.finish != Finish::Paper {
        return text;
    }
    let text = text.tabular();
    if config.appearance.font.is_some() {
        text
    } else {
        text.font("monospace")
    }
}

// the family drawn when `appearance.font` is unset: defaults to JetBrainsMono Nerd Font
pub const FONT: &str = "JetBrainsMono Nerd Font";

/*
 * the family the shell's text is set in: `appearance.font`, else Open Sauce One. A set family still
 * resolves through fontconfig. The runtime sets weights only from static files, so a family counts
 * when fontconfig finds it in a SemiBold of its own, not a variable font's instance
 */
pub fn font(app: App) -> App {
    let chosen = crate::config::get().appearance.font.clone();
    // by its family, not its full name, which may add the style
    let static_face = |family: &str| {
        let semibold = || -> Option<(String, String)> {
            let fontconfig = Fontconfig::new()?;
            let mut pattern = Pattern::new(&fontconfig).ok()?;

            pattern
                .add_string(FC_FAMILY, &CString::new(family).ok()?)
                .ok()?;
            pattern.add_string(FC_STYLE, c"SemiBold").ok()?;

            let found = pattern.font_match().ok()?;

            Some((
                found.get_string(FC_FAMILY).ok()?.to_owned(),
                found.filename().ok()?.to_owned(),
            ))
        };

        semibold().is_some_and(|(found, path)| {
            found.eq_ignore_ascii_case(family) && !path.contains("Variable")
        })
    };

    match chosen {
        Some(family) => {
            if !static_face(&family) {
                eprintln!(
                    "kanade: appearance.font {family} has no static SemiBold, so its weights may \
                     all draw regular"
                );
            }

            app.font(&family)
        }
        None => {
            crate::face::install();

            app.font(FONT)
        }
    }
}

// how faded a control is while it has nothing to do
pub const DISABLED: f32 = 0.35;

/*
 * the shell's dot matrix, seven rows of round dots as the Desk's clock draws a time: the numerals
 * a Surface reads out, and the signs around them (a decimal point, a percent, an exponent). A
 * missing glyph leaves the caller on its text fallback. The Desk supplies its own clock alphabet.
 */
pub mod dots {
    use kanade_runtime::{Dots, Widget};

    use super::Color;

    // the rows every glyph draws in
    pub const ROWS: usize = 7;

    // one glyph: its rows, a bit a dot from the left, and how many columns it takes
    pub fn glyph(letter: char) -> Option<([u8; ROWS], usize)> {
        let (rows, columns) = match letter {
            '0' => (
                [
                    0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
                ],
                5,
            ),
            '1' => (
                [
                    0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
                ],
                5,
            ),
            '2' => (
                [
                    0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
                ],
                5,
            ),
            '3' => (
                [
                    0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
                ],
                5,
            ),
            '4' => (
                [
                    0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
                ],
                5,
            ),
            '5' => (
                [
                    0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
                ],
                5,
            ),
            '6' => (
                [
                    0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
                ],
                5,
            ),
            '7' => (
                [
                    0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
                ],
                5,
            ),
            '8' => (
                [
                    0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
                ],
                5,
            ),
            '9' => (
                [
                    0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
                ],
                5,
            ),
            // a float's exponent, as `1e20` shows very large and small values
            'e' => (
                [
                    0b00000, 0b00000, 0b01110, 0b10001, 0b11111, 0b10000, 0b01110,
                ],
                5,
            ),
            '.' => ([0, 0, 0, 0, 0, 0b11, 0b11], 2),
            ',' => ([0, 0, 0, 0, 0, 0b11, 0b01], 2),
            '-' => ([0, 0, 0, 0b11111, 0, 0, 0], 5),
            '+' => ([0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0], 5),
            ':' => ([0, 0, 0b1, 0, 0b1, 0, 0], 1),
            '/' => (
                [
                    0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000,
                ],
                5,
            ),
            'x' | '\u{d7}' => (
                [
                    0b00000, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b00000,
                ],
                5,
            ),
            '=' => ([0, 0, 0b11111, 0, 0b11111, 0, 0], 5),
            '%' => (
                [
                    0b11001, 0b11011, 0b00100, 0b01000, 0b11011, 0b10011, 0b00000,
                ],
                5,
            ),
            '\u{b0}' => ([0b111, 0b101, 0b111, 0, 0, 0, 0], 3),
            ' ' => ([0; ROWS], 2),
            _ => return None,
        };

        Some((rows, columns))
    }

    /*
     * the dots of `text`, a column and row each from its top left, and how many columns it takes: a
     * column of air between glyphs. None when a character is not in the matrix
     */
    pub fn draw(text: &str) -> Option<(Vec<(usize, usize)>, usize)> {
        draw_with(text, glyph)
    }

    fn draw_with(
        text: &str,
        glyph: fn(char) -> Option<([u8; ROWS], usize)>,
    ) -> Option<(Vec<(usize, usize)>, usize)> {
        let mut dots = Vec::new();
        let mut columns = 0;

        for letter in text.chars() {
            let (rows, wide) = glyph(letter)?;

            for (row, bits) in rows.iter().enumerate() {
                for column in 0..wide {
                    if bits & (1 << (wide - 1 - column)) != 0 {
                        dots.push((columns + column, row));
                    }
                }
            }

            columns += wide + 1;
        }

        Some((dots, columns.saturating_sub(1)))
    }

    /*
     * `text` drawn in dots `pitch` apart and `radius` round in `ink`, none when a character is not
     * in the matrix or nothing draws (a space alone)
     */
    pub fn text(text: &str, pitch: f32, radius: f32, ink: Color) -> Option<impl Widget + use<>> {
        // Keep dots round and the seven-row baseline fixed. Scale only horizontal air.
        let gap = (pitch - 2.0 * radius).max(0.0);
        let advance = pitch + (super::space::scaled(gap) - gap);
        matrix(draw(text)?, pitch, advance, radius, ink)
    }

    pub(crate) fn fixed(
        text: &str,
        glyph: fn(char) -> Option<([u8; ROWS], usize)>,
        pitch: f32,
        radius: f32,
        ink: Color,
    ) -> Option<impl Widget + use<>> {
        matrix(draw_with(text, glyph)?, pitch, pitch, radius, ink)
    }

    fn matrix(
        (dots, columns): (Vec<(usize, usize)>, usize),
        pitch: f32,
        advance: f32,
        radius: f32,
        ink: Color,
    ) -> Option<impl Widget + use<>> {
        if dots.is_empty() {
            return None;
        }

        let offsets = dots
            .into_iter()
            .map(|(column, row)| {
                (
                    dot_start(column, advance, radius),
                    dot_start(row, pitch, radius),
                )
            })
            .collect();

        Some(Dots::new(
            columns as f32 * advance,
            ROWS as f32 * pitch,
            offsets,
            radius,
            ink,
        ))
    }

    fn dot_start(index: usize, step: f32, radius: f32) -> f32 {
        index as f32 * step + step / 2.0 - radius
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        // every glyph stays inside the matrix: seven rows, and no dot past its columns
        #[test]
        fn every_glyph_fits_the_matrix() {
            for letter in "0123456789e.,-+:/x\u{d7}=%\u{b0} ".chars() {
                let (rows, columns) = glyph(letter).unwrap_or_else(|| panic!("{letter:?}"));

                assert!(columns > 0 && columns <= 5, "{letter:?}: {columns}");
                for bits in rows {
                    assert_eq!(bits >> columns, 0, "{letter:?} draws past {columns}");
                }
            }
        }

        #[test]
        fn a_string_takes_its_glyphs_and_a_column_between() {
            // 100: three five-column digits, a column of air after each but the last
            assert_eq!(draw("100").map(|(_, columns)| columns), Some(17));
            assert_eq!(draw("1").map(|(_, columns)| columns), Some(5));
            assert_eq!(draw("").map(|(_, columns)| columns), Some(0));
            // a space has a width and no dots
            assert_eq!(
                draw(" ").map(|(dots, columns)| (dots.len(), columns)),
                Some((0, 2))
            );
        }

        #[test]
        fn a_glyph_it_has_not_got_is_none() {
            assert!(glyph('Z').is_none());
            assert!(draw("8 Z").is_none());
            assert!(text("Z", 2.0, 1.0, Color::WHITE).is_none());
            // A space alone leaves the caller on its text fallback.
            assert!(text(" ", 2.0, 1.0, Color::WHITE).is_none());
        }

        #[test]
        fn dots_stay_centered_in_their_cells() {
            assert_eq!(dot_start(0, 2.5, 1.0), 0.25);
            assert_eq!(dot_start(16, 2.5, 1.0), 40.25);
            assert_eq!(dot_start(6, 2.5, 1.0), 15.25);
            assert!((dot_start(1, 3.5, 1.4) - 3.85).abs() < 0.001);
        }

        // a digit is its lit dots, no more: 0 is a ring of 19
        #[test]
        fn a_digit_draws_its_lit_dots() {
            assert_eq!(draw("0").map(|(dots, _)| dots.len()), Some(19));
            assert_eq!(draw(":").map(|(dots, _)| dots.len()), Some(2));
        }
    }
}

pub mod text {
    // secondary lines, captions, a status under a name
    pub const LABEL_SMALL: f32 = 12.0;

    // a title in a row or a Compact Presentation
    pub const LABEL: f32 = 13.0;

    pub const BODY: f32 = 14.0;

    // a Peek Presentation's label
    pub const BODY_LARGE: f32 = 15.0;

    // a query being typed
    pub const TITLE: f32 = 16.0;

    // a Peek's numbers, an Expanded Presentation's label
    pub const TITLE_LARGE: f32 = 17.0;

    // the one number a Surface is about, like the temperature now
    pub const DISPLAY: f32 = 44.0;

    pub const MEDIUM: u16 = 500;
    pub const SEMIBOLD: u16 = 600;
}

pub mod radius {
    // a progress bar, a caret, a scroll thumb
    pub const HAIRLINE: f32 = 1.5;

    // cover art or a notification tile in a Compact Presentation
    pub const ART_COMPACT: f32 = 6.0;

    // an app icon without a picture
    pub const ICON: f32 = 7.0;

    // a compact button, segmented control, or input field
    #[allow(dead_code)]
    pub const CONTROL: f32 = 8.0;

    // cover art or a notification tile in a Peek Presentation
    pub const ART_PEEK: f32 = 9.0;

    // a notification tile on a card
    pub const TILE: f32 = 10.0;

    // a launcher row, cover art on the Media Surface
    pub const ROW: f32 = 12.0;

    // a notification card
    pub const CARD: f32 = 16.0;

    // a full-pill capsule
    #[allow(dead_code)]
    pub const PILL: f32 = 999.0;
}

pub mod space {
    pub(crate) fn scaled(gap: f32) -> f32 {
        scaled_for(gap, &super::current().appearance)
    }

    pub(crate) fn scaled_for(gap: f32, appearance: &super::Appearance) -> f32 {
        gap * appearance.spacing.clamp(80, 120) as f32 / 100.0
    }

    // tight gap between paired icon and label or stacked caption lines
    #[allow(dead_code)]
    pub const GAP_TIGHT: f32 = 6.0;

    // standard macOS control spacing between sibling items
    #[allow(dead_code)]
    pub const GAP: f32 = 10.0;

    // separation between distinct groups or sections inside a Surface
    #[allow(dead_code)]
    pub const SECTION: f32 = 16.0;

    // a Surface's content from the body's edge, concentric with its corner
    pub const INSET: f32 = 20.0;

    // a pressable target is never smaller than 24 px
    pub const TARGET: f32 = 24.0;
}

// Wallpaper-derived app colors, as shown behind the Island in finish previews.
pub fn roles() -> ThemeRoles {
    crate::appearance::roles(crate::config::get().appearance.tone)
}

impl ThemeRoles {
    pub(crate) fn accented(mut self, appearance: &Appearance, wallpaper: Option<Color>) -> Self {
        let color = match appearance.accent {
            Accent::Finish => None,
            Accent::Wallpaper => wallpaper,
            Accent::Custom => appearance
                .custom_accent
                .as_deref()
                .and_then(crate::appearance::hex),
        };
        let Some(color) = color.or_else(|| appearance.high_contrast.then_some(self.primary)) else {
            return self;
        };
        let grounds = self.grounds();
        let ink = contrasting_ink(self.surface);
        self.primary = readable_on(color, ink, &grounds, appearance.high_contrast);
        self.on_primary = self.surface;
        self
    }

    // a track or Satellite as it shows, `surface_container_high` over the surface
    pub fn track(&self) -> Color {
        over(self.surface_container_high, self.surface)
    }

    // the grounds a control sits on in a window: the page, a card, the sidebar, a trough
    fn grounds(&self) -> [Color; 4] {
        [
            self.surface,
            self.card(),
            over(self.surface_container, self.surface),
            self.track(),
        ]
    }

    /*
     * the edge of a control (a field, a trough, an off switch), the faintest step from the surface
     * toward the secondary text that is 3:1 against every ground (WCAG 1.4.11). The roles'
     * `outline` is a quiet hairline for lines that carry nothing
     */
    pub fn edge(&self) -> Color {
        let grounds = self.grounds();

        let variant = over(self.on_surface_variant, self.surface);

        (1..=20)
            .map(|step| mix(self.surface, variant, step as f32 / 20.0))
            .find(|edge| grounds.iter().all(|&ground| contrast(*edge, ground) >= 3.1))
            .unwrap_or(self.on_surface)
    }

    // a card on the page: a step the eye finds without a shadow, where `surface_container` is faint
    pub fn card(&self) -> Color {
        let card = mix(self.surface, self.on_surface, 0.05);
        if contrast(self.on_surface, card) >= 4.5 {
            card
        } else {
            self.surface
        }
    }

    // the keyboard's ring: the accent while it is 3:1 against every ground, else the text color
    pub fn ring(&self) -> Color {
        let grounds = self.grounds();

        if grounds
            .iter()
            .all(|&ground| contrast(self.primary, ground) >= 3.1)
        {
            self.primary
        } else {
            self.on_surface
        }
    }

    pub(crate) fn faded_secondary(&self, pane: Color, opacity: f32) -> Color {
        let minimum = if current().appearance.high_contrast {
            7.0
        } else {
            4.5
        };
        let dark = over(pane, BLACK);
        let light = over(pane, WHITE);
        let weakest = |ink| contrast(over(ink, dark), dark).min(contrast(over(ink, light), light));
        let variant = self.on_surface_variant;
        [faded(variant, opacity), variant, self.on_surface]
            .into_iter()
            .find(|&ink| weakest(ink) >= minimum)
            .unwrap_or_else(|| {
                if weakest(BLACK) > weakest(WHITE) {
                    BLACK
                } else {
                    WHITE
                }
            })
    }

    // a quiet macOS hairline separator between rows or sections
    #[allow(dead_code)]
    pub fn divider(&self) -> Color {
        let opacity = if luminance(self.surface) > 0.5 {
            0.36
        } else {
            0.44
        };
        faded(self.outline, opacity)
    }

    // subtle pointer hover wash over the surface
    #[allow(dead_code)]
    pub fn hover(&self) -> Color {
        let amount = if luminance(self.surface) > 0.5 {
            0.055
        } else {
            0.08
        };
        mix(self.surface, self.on_surface, amount)
    }

    // tactile pressed wash over the surface
    #[allow(dead_code)]
    pub fn pressed(&self) -> Color {
        let amount = if luminance(self.surface) > 0.5 {
            0.10
        } else {
            0.14
        };
        mix(self.surface, self.on_surface, amount)
    }
}

// `color` at `opacity`, to fade a single text without a group of its own
pub fn faded(color: Color, opacity: f32) -> Color {
    let alpha = (f32::from(color.alpha()) * opacity.clamp(0.0, 1.0)).round() as u8;

    Color::rgba(color.red(), color.green(), color.blue(), alpha)
}

// chroma, how far from grey; unlike HSL saturation a near-black red does not count as vivid
pub fn saturation(color: Color) -> f32 {
    let [r, g, b] = channels(color);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));

    max - min
}

fn interpolate(from: Color, to: Color, amount: f32) -> Color {
    let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    Color::rgba(
        channel(from.red(), to.red()),
        channel(from.green(), to.green()),
        channel(from.blue(), to.blue()),
        channel(from.alpha(), to.alpha()),
    )
}

pub fn mix(from: Color, to: Color, amount: f32) -> Color {
    let [from, to] = [channels(from), channels(to)];
    let channel = |index: usize| {
        let value = from[index] + (to[index] - from[index]) * amount;

        (value * 255.0).round() as u8
    };

    Color::rgb(channel(0), channel(1), channel(2))
}

pub(crate) fn readable_on(
    color: Color,
    ink: Color,
    grounds: &[Color],
    high_contrast: bool,
) -> Color {
    let minimum = if high_contrast { 7.0 } else { 4.5 };
    (0..=32)
        .map(|i| mix(color, ink, i as f32 / 32.0))
        .find(|&candidate| grounds.iter().all(|&g| contrast(candidate, g) >= minimum))
        .unwrap_or(ink)
}

pub(crate) const fn maximum_contrast_pair() -> (Color, Color) {
    (BLACK, WHITE)
}

pub(crate) fn contrasting_ink(surface: Color) -> Color {
    if luminance(surface) > 0.18 {
        BLACK
    } else {
        WHITE
    }
}

// WCAG contrast ratio, 1 to 21
pub fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));

    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn luminance(color: Color) -> f32 {
    static LINEAR: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|index| {
            let channel = index as f32 / 255.0;
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let linear = &*LINEAR;
    let [r, g, b] = [color.red(), color.green(), color.blue()].map(|v| linear[v as usize]);

    0.2126 * r + 0.7152 * g + 0.0722 * b
}

// `top` drawn over the opaque `under`
pub fn over(top: Color, under: Color) -> Color {
    let share = f32::from(top.alpha()) / 255.0;
    let mix = |top: u8, under: u8| {
        (f32::from(top) * share + f32::from(under) * (1.0 - share)).round() as u8
    };

    Color::rgba(
        mix(top.red(), under.red()),
        mix(top.green(), under.green()),
        mix(top.blue(), under.blue()),
        under.alpha(),
    )
}

pub fn channels(color: Color) -> [f32; 3] {
    [color.red(), color.green(), color.blue()].map(|channel| f32::from(channel) / 255.0)
}

pub(crate) const SWATCHES: &[(&str, &str)] = &[
    ("Ink", "#171921"),
    ("Slate", "#39465A"),
    ("Mist", "#CCD6E4"),
    ("Paper", "#FAF6ED"),
    ("Amber", "#ECA743"),
    ("Coral", "#DF625B"),
    ("Rose", "#C95385"),
    ("Iris", "#8865D4"),
    ("Cobalt", "#485BFF"),
    ("Sky", "#64BCF1"),
    ("Jade", "#279983"),
    ("Mint", "#99E4C3"),
];

/// Settings uses the active finish. Tone swatches keep their own preview palette.
#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub paper: Color,
    pub inset: Color,
    pub ink: Color,
    pub graphite: Color,
    pub cobalt: Color,
    pub link: Color,
    pub rule: Color,
    pub warning: Color,
    pub critical: Color,
}

impl Palette {
    pub(crate) fn notebook(tone: Tone) -> Self {
        match tone {
            Tone::Light => Self {
                paper: Color::rgb(247, 247, 242),
                inset: Color::rgb(239, 239, 232),
                ink: Color::rgb(23, 25, 27),
                graphite: Color::rgb(101, 106, 103),
                cobalt: Color::rgb(72, 91, 255),
                link: Color::rgb(53, 72, 213),
                rule: Color::rgb(220, 221, 213),
                warning: SIGNALS_LIGHT.warning,
                critical: SIGNALS_LIGHT.critical,
            },
            Tone::Dark => Self {
                paper: Color::rgb(23, 25, 27),
                inset: Color::rgb(32, 35, 38),
                ink: Color::rgb(241, 241, 235),
                graphite: Color::rgb(169, 174, 170),
                cobalt: Color::rgb(136, 150, 255),
                link: Color::rgb(166, 176, 255),
                rule: Color::rgb(55, 60, 59),
                warning: SEMANTIC.warning,
                critical: Color::rgb(255, 129, 116),
            },
        }
    }

    pub(crate) fn shell(self) -> ThemeRoles {
        ThemeRoles {
            primary: self.cobalt,
            on_primary: self.paper,
            surface: self.paper,
            on_surface: self.ink,
            on_surface_variant: self.graphite,
            surface_container: self.inset,
            surface_container_high: self.inset,
            outline: self.rule,
        }
    }

    pub fn for_tone(tone: Tone) -> Self {
        let a = &current().appearance;
        let tone = if a.tone_mode == ToneMode::Manual {
            tone
        } else {
            a.tone
        };
        let roles = crate::appearance::active_roles(a, tone);
        Self::from_roles(roles, tone, a.high_contrast)
    }

    pub(crate) fn from_roles(roles: ThemeRoles, tone: Tone, high_contrast: bool) -> Self {
        let paper = roles.surface;
        let inset = over(roles.surface_container, paper);
        let ink = roles.on_surface;
        let readable = |color| readable_on(color, ink, &[paper, inset], high_contrast);
        let signals = Self::notebook(tone);
        Self {
            paper,
            inset,
            ink,
            graphite: readable(over(roles.on_surface_variant, paper)),
            cobalt: roles.primary,
            link: readable(roles.primary),
            rule: over(roles.outline, paper),
            warning: readable(signals.warning),
            critical: readable(signals.critical),
        }
    }

    pub(crate) fn preview(tone: Tone) -> Self {
        match tone {
            crate::look::Tone::Light => Self::notebook(Tone::Light),
            crate::look::Tone::Dark => Self {
                paper: Color::rgb(23, 25, 27),
                inset: Color::rgb(34, 37, 40),
                ink: Color::rgb(247, 247, 242),
                graphite: Color::rgb(175, 180, 178),
                cobalt: Color::rgb(130, 150, 255),
                link: Color::rgb(159, 175, 255),
                rule: Color::rgb(60, 64, 67),
                warning: SEMANTIC.warning,
                critical: Color::rgb(255, 129, 116),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finish_controls_follow_the_output_and_keep_accessible_surfaces_solid() {
        use kanade_runtime::{Size, Widget};

        let mut config = Config::default();
        let a = &mut config.appearance;
        assert_eq!(corner(a, Finish::Paper, 20.0), 0.0);
        assert_eq!(corner(a, Finish::Mono, 20.0), 20.0);
        a.radius = 13;
        a.opacity = 65;
        a.spacing = 120;
        a.finish = Finish::Blur;
        a.blur_enabled = false;
        let enter = |config| {
            Output(OUTPUT.replace(Some(Frame {
                name: String::from("custom"),
                config: Arc::new(config),
                roles: OnceCell::from(ISLAND_DARK),
            })))
        };
        let _output = enter(config.clone());
        assert_eq!(panel_radius(20.0), 13.0);
        assert_eq!(body_radius(24.0), 13.0);
        assert_eq!(space::scaled(space::INSET), 24.0);
        let digits = dots::text("1", 3.0, 1.0, Color::WHITE).unwrap();
        assert!(matches!(digits.width(), Size::Fixed(w) if (w - 16.0).abs() < 0.001));
        assert!(matches!(digits.height(), Size::Fixed(h) if (h - 21.0).abs() < 0.001));
        let fixed = dots::fixed("1", dots::glyph, 3.0, 1.0, Color::WHITE).unwrap();
        assert!(matches!(fixed.width(), Size::Fixed(15.0)));
        assert!(matches!(fixed.height(), Size::Fixed(21.0)));
        assert_eq!(crate::pane::body_fill().alpha(), 166);
        assert!(!blur_enabled());
        config.appearance.blur_enabled = true;
        config.appearance.high_contrast = true;
        let _contrast = enter(config);
        assert_eq!(crate::pane::body_fill().alpha(), 255);
        assert!(!blur_enabled());
    }

    #[test]
    fn accents_stay_readable_on_shell_and_controls() {
        for tone in [Tone::Dark, Tone::Light] {
            for finish in [Finish::Paper, Finish::Mono, Finish::Blur] {
                let base = crate::appearance::island_roles(finish, tone);
                for hex in ["#ffffff", "#000000", "#808080", "#ff22aa"] {
                    let mut a = Appearance::default();
                    a.accent = Accent::Custom;
                    a.custom_accent = Some(hex.to_owned());
                    let roles = base.accented(&a, None);
                    assert!(contrast(roles.primary, roles.on_primary) >= 4.5);
                    for g in roles.grounds() {
                        assert!(contrast(roles.primary, g) >= 4.5);
                    }
                }
            }
        }
    }

    fn roles(surface: Color, text: Color, primary: Color, container: u8, high: u8) -> ThemeRoles {
        let alpha =
            |color: Color, alpha| Color::rgba(color.red(), color.green(), color.blue(), alpha);

        ThemeRoles {
            primary,
            on_primary: surface,
            surface,
            on_surface: text,
            on_surface_variant: text,
            surface_container: alpha(text, container),
            surface_container_high: alpha(text, high),
            outline: alpha(text, 64),
        }
    }

    #[test]
    fn secondary_fade_checks_the_composited_ink() {
        let mut appearance = Appearance::default();
        appearance.surface = Some("#777777".into());
        let custom = ISLAND_LIGHT.personalized(&appearance, None);
        for high_contrast in [false, true] {
            let mut config = Config::default();
            config.appearance.high_contrast = high_contrast;
            let _output = Output(OUTPUT.replace(Some(Frame {
                name: String::from("launcher"),
                config: Arc::new(config),
                roles: OnceCell::new(),
            })));
            for roles in [ISLAND_LIGHT, ISLAND_DARK, custom] {
                let ground = roles.surface;
                let shown = over(roles.faded_secondary(ground, 0.85), ground);
                let minimum = if high_contrast { 7.0_f32 } else { 4.5 };
                assert!(
                    contrast(shown, ground)
                        >= minimum.min(contrast(contrasting_ink(ground), ground))
                );
            }
            if !high_contrast {
                assert_eq!(
                    ISLAND_DARK.faded_secondary(ISLAND_DARK.surface, 0.85),
                    faded(ISLAND_DARK.on_surface_variant, 0.85)
                );
                assert_eq!(
                    ISLAND_LIGHT.faded_secondary(ISLAND_LIGHT.surface, 0.85),
                    ISLAND_LIGHT.on_surface_variant
                );
            }
        }
    }

    #[test]
    fn secondary_ink_stays_readable_over_blur_and_reduced_opacity() {
        for roles in [ISLAND_DARK, ISLAND_LIGHT] {
            for opacity in [1.0, 0.90] {
                let pane = faded(roles.surface, crate::pane::BLUR_FILL * opacity);
                let ink = roles.faded_secondary(pane, 0.85);
                for backdrop in [BLACK, WHITE] {
                    let ground = over(pane, backdrop);
                    assert!(contrast(over(ink, ground), ground) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn a_control_edge_interpolates_to_the_composited_variant() {
        let roles = ThemeRoles {
            surface: Color::rgb(246, 246, 250),
            on_surface_variant: Color::rgba(60, 60, 67, 210),
            ..ISLAND_LIGHT
        };
        let endpoint = over(roles.on_surface_variant, roles.surface);

        assert_eq!(endpoint, Color::rgb(93, 93, 99));
        assert_eq!(mix(roles.surface, endpoint, 1.0), endpoint);
    }

    // a control's edge and the ring read at 3:1 on every ground, in dark and light tones and on a
    // wallpaper's accent that is too dim or too bright for its tone
    #[test]
    fn a_control_edge_and_the_ring_reach_three_to_one_in_every_tone() {
        let dark = Color::rgb(18, 19, 22);
        let light = Color::rgb(250, 248, 252);
        let near_black = Color::rgb(230, 225, 232);
        let near_white = Color::rgb(30, 28, 34);

        for roles in [
            ISLAND_DARK,
            ISLAND_LIGHT,
            roles(dark, near_black, Color::rgb(208, 188, 255), 20, 36),
            roles(light, near_white, Color::rgb(103, 80, 164), 14, 26),
            roles(dark, near_black, Color::rgb(60, 50, 90), 20, 36),
            roles(light, near_white, Color::rgb(230, 220, 255), 14, 26),
        ] {
            assert!(contrast(roles.edge(), roles.card()) >= 3.0);
            for fill in [roles.track(), mix(roles.track(), roles.on_surface, 0.12)] {
                assert!(contrast(roles.on_surface, fill) >= 3.0);
            }
            for ground in roles.grounds() {
                assert!(contrast(roles.edge(), ground) >= 3.0, "edge on {ground:?}");
                assert!(contrast(roles.ring(), ground) >= 3.0, "ring on {ground:?}");
            }
        }
    }

    #[test]
    fn paper_uses_visible_grounds_for_links_and_signals_during_a_tone_change() {
        let mut config = Config::default();
        config.appearance.finish = Finish::Paper;
        config.appearance.tone = Tone::Light;
        let dark = Palette::notebook(Tone::Dark).shell();
        let _output = Output(OUTPUT.replace(Some(Frame {
            name: String::from("paper"),
            config: Arc::new(config),
            roles: OnceCell::from(dark),
        })));
        let visible = paper().unwrap();
        assert_eq!(visible.cobalt, dark.primary);
        for ground in [visible.paper, visible.inset] {
            for ink in [visible.link, visible.warning, visible.critical] {
                assert!(contrast(ink, ground) >= 4.5);
            }
        }
    }

    #[test]
    fn paper_matches_the_living_notebook_tokens() {
        let tokens = |tone| {
            let p = Palette::notebook(tone);
            [
                p.paper, p.inset, p.ink, p.cobalt, p.link, p.graphite, p.rule,
            ]
            .map(|color| {
                assert_eq!(color.alpha(), 255);
                u32::from_be_bytes([0, color.red(), color.green(), color.blue()])
            })
        };
        assert_eq!(
            tokens(Tone::Light),
            [
                0xf7f7f2, 0xefefe8, 0x17191b, 0x485bff, 0x3548d5, 0x656a67, 0xdcddd5
            ]
        );
        assert_eq!(
            tokens(Tone::Dark),
            [
                0x17191b, 0x202326, 0xf1f1eb, 0x8896ff, 0xa6b0ff, 0xa9aeaa, 0x373c3b
            ]
        );
    }

    #[test]
    fn paper_text_progress_and_focus_contrast_in_both_tones() {
        for tone in [Tone::Light, Tone::Dark] {
            let p = Palette::notebook(tone);
            let roles = p.shell();
            assert_eq!(roles.ring(), p.cobalt);
            assert_eq!(roles.track(), p.inset);
            assert!(contrast(roles.primary, roles.on_primary) >= 4.5);
            for ground in [roles.surface, roles.track()] {
                assert_eq!(ground.alpha(), 255);
                assert!(contrast(roles.on_surface, ground) >= 7.0);
                for text in [roles.on_surface_variant, p.link, p.critical, p.warning] {
                    assert!(contrast(text, ground) >= 4.5);
                }
                assert!(contrast(p.cobalt, ground) >= 3.0);
                assert!(contrast(p.rule, ground) < 3.0);
            }
        }
    }

    #[test]
    fn settings_text_and_controls_keep_contrast_on_both_grounds() {
        use crate::look::Tone;
        for tone in [Tone::Light, Tone::Dark] {
            let p = Palette::for_tone(tone);
            for ground in [p.paper, p.inset] {
                for text in [p.ink, p.graphite, p.link, p.warning, p.critical] {
                    assert!(contrast(text, ground) >= 4.5, "{text:?} on {ground:?}");
                }
                assert!(contrast(p.cobalt, ground) >= 3.0);
                assert!(contrast(p.rule, ground) > 1.0 && contrast(p.rule, ground) < 3.0);
            }
            assert!(contrast(p.paper, p.cobalt) >= 4.5);
        }
    }

    #[test]
    fn macos_surface_hierarchy_and_hairline_tokens_stay_ordered() {
        for roles in [ISLAND_DARK, ISLAND_LIGHT] {
            let divider = roles.divider();
            assert!(divider.alpha() > 0 && divider.alpha() < roles.outline.alpha());

            // Hover and pressed states step monotonically away from the base surface.
            let hover_c = contrast(roles.hover(), roles.surface);
            let pressed_c = contrast(roles.pressed(), roles.surface);
            assert!(hover_c > 1.0, "hover must differ from surface");
            assert!(pressed_c > hover_c, "pressed must be stronger than hover");
        }

        // Glass outer hairlines and specular edges stay visible in both light and dark modes.
        assert!(GLASS_DARK_EDGE.alpha() > GLASS_DARK_RIM.alpha());
        assert!(GLASS_LIGHT_EDGE.alpha() > GLASS_LIGHT_RIM.alpha());
        assert!(GLASS_DARK_OUTER.alpha() > 0);
        assert!(GLASS_LIGHT_OUTER.alpha() > 0);
        assert!(SHADOW_AMBIENT.alpha() > SHADOW_CONTACT.alpha());
    }
}
