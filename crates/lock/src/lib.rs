//! The lock screen from outside the runtime. niri waits a second for a lock surface on every
//! output and shows red where none came. So this crate holds `ext-session-lock` over its own
//! Wayland connection, and draws each lock surface on the CPU the moment niri sizes it: the
//! backdrop, worked out ahead from the scene the shell hands it, the clock, who is signed in and a
//! black pill for the password.
//!
//! The shell keeps what the lock means: it hands a scene per output, gets the password typed, and
//! asks to unlock once PAM accepts it.

#![forbid(unsafe_code)]

mod client;
mod paint;
mod picture;
mod preview;
pub mod stage;
mod text;
mod wake;

use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use smithay_client_toolkit::reexports::calloop::channel::{self, Sender};

pub use picture::Picture;
pub use preview::preview;
pub use text::FontFile;
pub use zeroize::Zeroizing;

// a color with plain alpha
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Color {
    pub const fn rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    // its alpha times `opacity`
    pub(crate) fn faded(self, opacity: f32) -> Self {
        Self {
            alpha: (f32::from(self.alpha) * opacity.clamp(0.0, 1.0)).round() as u8,
            ..self
        }
    }

    pub(crate) fn skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba8(self.red, self.green, self.blue, self.alpha)
    }
}

// a picture's file as last written, so one written over at the same path decodes again
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Image {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
}

impl Image {
    pub fn new(path: PathBuf) -> Image {
        let modified = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok();
        Image { path, modified }
    }
}

// what the lock screen shows behind everything
#[derive(Debug, Clone, PartialEq)]
pub enum Backdrop {
    // a wallpaper covering the output, blurred or not, under a shade; `otherwise` until it decodes
    Wallpaper {
        image: Image,
        blurred: bool,
        shade: Color,
        scrim: Color,
        otherwise: Color,
    },
    Solid(Color),
}

// the faces the lock screen's text is set in, the time in its own
#[derive(Debug, Clone, PartialEq)]
pub struct Fonts {
    pub regular: FontFile,
    pub medium: FontFile,
    pub semibold: FontFile,
    pub display: FontFile,

    // Faces for characters missing from the selected family, in preference order.
    pub fallbacks: Vec<FontFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    Mono,
    Paper,
    Blur,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub finish: Finish,
    pub text: Color,
    pub muted: Color,
    pub critical: Color,

    pub plate: Color,
    pub rim: Color,
    pub action: Color,
    pub on_action: Color,
}

// the machine's battery, as the lock screen shows it: the percent, and whether the charger is in
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

// Track data only crosses into the lock scene with explicit permission.
#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub title: String,
    pub artist: String,
    pub cover: Option<Arc<Picture>>,
    pub progress: Option<Progress>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub at: Instant,
    pub position: Duration,
    pub length: Duration,
    pub rate: f64,
}

impl Progress {
    pub(crate) fn position(self, now: Instant) -> Duration {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f64();
        let moved =
            Duration::try_from_secs_f64(elapsed * self.rate.max(0.0)).unwrap_or(Duration::MAX);
        self.position.saturating_add(moved).min(self.length)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    pub playing: bool,
    pub previous: bool,
    pub play_pause: bool,
    pub next: bool,
    pub details: Option<Details>,
}

// a media control drawn, and pressed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaControl {
    Previous,
    PlayPause,
    Next,
    Seek { at: Instant, to: Duration },
}

// what a hand did on a lock surface
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    // a key, a button, a wheel, or the pointer moved
    Touch,

    // a media control was pressed
    Media(MediaControl),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockLayout {
    Classic,
    Stacked,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Auto,
    Left,
    Center,
    Right,
}

/// Logical pixels. The clock stays within the space reserved above the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preferences {
    pub placement: Placement,
    pub clock_px: u8,
    pub clock_layout: ClockLayout,
    pub battery: bool,
    pub weather: bool,
    pub avatar: bool,
    /// Maximum radius for field, status and media. None uses the finish's plates and a round field.
    pub radius: Option<u8>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            placement: Placement::Auto,
            clock_px: 112,
            clock_layout: ClockLayout::Classic,
            battery: true,
            weather: false,
            avatar: true,
            radius: None,
        }
    }
}

/// Optional decoration. Motion preferences are resolved by the shell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub depth: bool,
    pub animated: bool,
    pub spectrum: bool,
}

/// Nonblocking sink levels in percent, from bass to treble.
pub type Sample = fn(Instant) -> Option<[u8; 4]>;

// what one output's lock screen shows
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub preferences: Preferences,
    pub backdrop: Backdrop,
    pub date: String,
    pub time: String,

    // who is signed in, and their picture, else their initial on the plate
    pub name: String,
    pub face: Option<Image>,

    // under the field, in `palette.critical` if `critical`
    pub status: String,
    pub critical: bool,

    // passwords refused so far: each one more shakes the field
    pub refused: u64,

    // the keyboard layout in use as a short label, like "US", in the field beside Caps Lock; empty
    // when the shell does not know it or there is only one, and then nothing is drawn
    pub layout: String,

    // the battery, if there is one, and how many notifications wait: numbers only, never a
    // notification's content
    pub battery: Option<Battery>,
    pub temperature: Option<String>,
    pub waiting: usize,

    pub media: Option<Media>,

    pub palette: Palette,
    pub fonts: Fonts,
}

/*
 * what the lock did, as niri said; a lock is told by the newest `Locker::lock` it serves, so the
 * shell knows news of a lock from before a request it made
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    // every output shows a lock surface, and niri holds the lock; not said of one an unlock asked
    // while niri locked ends at once, only that it `Unlocked`. Said again of a lock held when
    // asked for again
    Locked(u64),

    // niri ended a lock it held, or never held it, as while another locker holds the session
    Finished(u64),

    // the lock asked to end did
    Unlocked(u64),

    // the connection to the compositor is gone, and with it the lock surfaces: niri stays locked
    Gone,
}

// a decoder of the pictures shown, the wallpaper and the face: an svg drawn with its longest side as many pixels across
pub type Decode = fn(&Path, u32) -> Option<Picture>;

// a password typed, when Enter is pressed; whether the shell took it, which empties the field
pub type Submit = Box<dyn FnMut(Zeroizing<String>) -> bool + Send>;

pub type Report = Box<dyn FnMut(News) + Send>;

/*
 * a key pressed, a button pressed, a wheel turned or the pointer moved a few pixels on a lock
 * surface, or a media control pressed there, on the lock's thread, which the shell may answer by
 * asking to unlock (`Locker::unlock`) or by asking the player. Called with the lock held or on its
 * way, and never for the pointer arriving on a surface; the shell decides what it means, this only
 * reports
 */
pub type Touch = Box<dyn FnMut(Input) + Send>;

// what the shell asks of the lock's thread
enum Ask {
    Lock(u64),
    Unlock,
    Scene(String, Box<Scene>, Effects, Sample, Option<Image>),

    // the monitors went off (true), or input lit them (false)
    Dark(bool),
}

// the lock screen's own connection and thread
pub struct Locker {
    asks: Sender<Ask>,
}

impl Locker {
    /*
     * connects to the compositor and starts the thread that holds the lock; none without a
     * compositor, `ext-session-lock`, shared memory or a thread
     */
    pub fn start(
        decode: Decode,
        submit: Submit,
        report: Report,
        touch: Touch,
    ) -> Result<Self, String> {
        let (asks, asked) = channel::channel();
        let (started, starting) = std::sync::mpsc::channel();

        thread::Builder::new()
            .name(String::from("kanade-lock"))
            .spawn(move || {
                // the report, kept here too, so a panic on this thread still says the lock is gone
                let report = Arc::new(Mutex::new(report));
                let reporting = Arc::clone(&report);
                let reported: Report = Box::new(move |news| {
                    (reporting.lock().unwrap_or_else(PoisonError::into_inner))(news);
                });
                let up = AtomicBool::new(false);

                let ran = panic::catch_unwind(AssertUnwindSafe(|| {
                    client::run(asked, decode, submit, reported, touch, &started, &up);
                }));

                // one that never started said so to `start`, which fails
                if ran.is_err() && up.load(Ordering::Relaxed) {
                    eprintln!("kanade: the lock's thread panicked");
                    (report.lock().unwrap_or_else(PoisonError::into_inner))(News::Gone);
                }
            })
            .map_err(|error| format!("cannot start the lock's thread: {error}"))?;

        starting
            .recv()
            .unwrap_or_else(|_| Err(String::from("the lock's thread ended as it started")))?;

        Ok(Self { asks })
    }

    /*
     * locks the session for `request`, unless it is locked or being locked, which then serves
     * it; an unlock still owed is dropped
     */
    pub fn lock(&self, request: u64) {
        let _ = self.asks.send(Ask::Lock(request));
    }

    // ends the lock, once niri holds it if it does not yet
    pub fn unlock(&self) {
        let _ = self.asks.send(Ask::Unlock);
    }

    /*
     * the monitors were powered off (`dark`), or input lit them again. The first key after they went
     * off is what woke them, so it is not typed into the password field; the lock cannot know of
     * any other way they went dark
     */
    pub fn dark(&self, dark: bool) {
        let _ = self.asks.send(Ask::Dark(dark));
    }

    /*
     * what the lock screen of `output`, by its name, shows; handed while unlocked too, so its
     * backdrop is worked out before a lock asks for it
     */
    pub fn scene(&self, output: &str, scene: Scene) {
        self.scene_with_effects(output, scene, Effects::default(), |_| None);
    }

    /// The sampler runs on the lock thread only for a visible, playing media panel.
    pub fn scene_with_effects(&self, output: &str, scene: Scene, effects: Effects, sample: Sample) {
        let mask = match &scene.backdrop {
            Backdrop::Wallpaper { image, .. } if effects.depth => {
                let mut path = image.path.clone();
                path.as_mut_os_string().push(".depth.png");
                std::fs::metadata(&path)
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| Image {
                        path,
                        modified: m.modified().ok(),
                    })
            }
            _ => None,
        };
        let _ = self.asks.send(Ask::Scene(
            output.to_owned(),
            Box::new(scene),
            effects,
            sample,
            mask,
        ));
    }
}
