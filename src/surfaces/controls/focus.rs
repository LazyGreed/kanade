//! Where the Controls Surface is for one visit: its top level or a sub-surface, and the keyboard's
//! ring on it. Written by input only, never by the view. Every target is a key away: the arrows
//! move the ring, Enter or Space presses it, Escape goes back a level, and levels move with Left and
//! Right.

use kanade_runtime::Key;
use kanade_runtime::service::Service;

use super::{arrange, audio, list};
use crate::sources::audio::Direction;
use crate::sources::audio::Node;
use crate::sources::power::Profile;
use crate::sources::wifi::{self, Secret};
use crate::surfaces::grid::moved;
use crate::surfaces::ring::Ring;
use crate::tiles::{Layout, Placed, Size, Tile};

// a password is at most 64 characters, the WPA key itself as hex
const MOST_SECRET: usize = 64;

// what shows in place of the top level, entered from one of its tiles
#[derive(Debug, Clone, PartialEq)]
pub enum Subsurface {
    // the networks in range
    Wifi,

    // a password being typed to join `ssid`, one of the networks
    Password {
        ssid: String,
        secret: Secret,
    },

    // the Bluetooth devices, paired and nearby
    Bluetooth,

    // the sound devices and the apps playing or recording
    Audio(audio::View),

    // Focus & Do Not Disturb detail drawer (DND, timed DND, Caffeine, Night Light)
    Focus,

    // the tiles being arranged: the draft, not yet saved, and the one chosen
    Arrange {
        original: Vec<Placed>,
        draft: Vec<Placed>,
        chosen: usize,
        mode: arrange::Mode,
        drag: Option<arrange::Drag>,
    },
}

// what the ring can be on, by what it is rather than where, so a network moving keeps it
#[derive(Debug, Clone, PartialEq)]
pub enum At {
    // the top level: the header's mute and Stop sharing controls and its pencil, which
    // arranges the tiles, then a radio's switch's knob and the rest of its tile, which opens its
    // sub-surface
    MuteMic,
    Stop,
    Edit,
    WifiSwitch,
    Wifi,
    BluetoothSwitch,
    Bluetooth,
    Caffeine,
    Dnd,
    NightLight,
    ChargeLimit,
    PowerProfile,
    Media,
    Capture,
    FocusSwitch,
    Focus,
    Speaker,

    // the chevron at the end of the speaker's level, which opens the Audio sub-surface
    Audio,
    Tab(Direction),
    AppsOnly,

    Brightness,
    Profile(Profile),

    // a listing sub-surface's back chevron and switch
    Back,
    Radio,

    // the Wi-Fi sub-surface's networks, by name
    Network(String),

    // the Bluetooth sub-surface's devices, by BlueZ's path: the device, then its Forget pill
    Device(String),
    Forget(String),

    // the code a pairing shows: it matches, or the pairing stops
    Confirm,
    Cancel,

    /*
     * the Audio sub-surface's: the default microphone's level, as `Speaker` is the default
     * speaker's, the devices to make the default, and the apps' levels
     */
    MicrophoneLevel,
    Output(Node),
    Input(Node),
    Stream(Node),

    // Stream and device both include their serial, so reconnects cannot steal focus.
    Route(Node),
    Destination(Node, Option<Node>),

    // the Focus detail drawer rows
    FocusDnd,
    FocusDndHour,
    FocusCaffeine,
    FocusNightLight,

    /*
     * the arrangement's: a tile to choose, what moves, resizes or takes out the chosen one, a tile
     * to bring back, and saving
     */
    Pick(Tile),
    Swap,
    Pair,
    Compact,
    Suggest,
    Earlier,
    Later,
    Resize(Size),
    Remove,
    Add(Tile),
    Layout(Layout),
    Restore,
    Done,
}

impl At {
    // Left and Right move it, rather than the ring
    fn level(&self) -> bool {
        matches!(
            self,
            At::Speaker | At::Brightness | At::MicrophoneLevel | At::Stream(_)
        )
    }
}

// what a key asks for beyond moving
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Press(At),

    // a level moved by wheel lines, positive lower, as `Slider::wheel` takes them
    Adjust(At, f32),

    // the password typed, to join with
    Join,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Focus {
    ring: Ring<At>,

    // none is the top level
    pub sub: Option<Subsurface>,

    // how far a listing sub-surface's rows scrolled, in pixels
    pub offset: f32,
}

impl Service for Focus {
    fn new() -> Self {
        Focus::default()
    }

    fn listen() {}
}

/*
 * a level's targets, row by row, each with where its middle is across the Surface from 0 to 1, so
 * Up and Down go to the nearest one. `rows` are a sub-surface's, top first, under its header, or at
 * the top level the tiles'; `stop` says a cast can be stopped
 */
fn grid(
    sub: Option<&Subsurface>,
    rows: Vec<Vec<(At, f32)>>,
    stop: bool,
    mute: bool,
) -> Vec<Vec<(At, f32)>> {
    match sub {
        // `rows` are the tiles' rows, then the sliders and the profiles
        None => {
            let mut grid = Vec::new();

            // the header's, above the rest and apart from where the ring starts
            let mut header = Vec::new();

            if mute {
                header.push((At::MuteMic, if stop { 0.62 } else { 0.90 }));
            }
            if stop {
                header.push((At::Stop, 0.8));
            }

            header.push((At::Edit, 0.99));
            grid.push(header);
            grid.extend(rows);
            grid.extend([
                vec![(At::Speaker, 0.40), (At::Audio, 0.91)],
                vec![(At::Brightness, 0.5)],
                Profile::ALL
                    .into_iter()
                    .zip(0..)
                    .map(|(profile, index)| {
                        let middle = (index as f32 + 0.5) / Profile::ALL.len() as f32;

                        (At::Profile(profile), middle)
                    })
                    .collect(),
            ]);
            grid
        }
        Some(Subsurface::Wifi | Subsurface::Bluetooth | Subsurface::Focus) => {
            let mut grid = vec![vec![(At::Back, 0.0), (At::Radio, 1.0)]];

            grid.extend(rows);
            grid
        }
        Some(Subsurface::Audio(_)) => {
            let mut grid = vec![vec![
                (At::Back, 0.03),
                (At::Tab(Direction::Output), 0.24),
                (At::Tab(Direction::Input), 0.56),
                (At::AppsOnly, 0.87),
            ]];

            grid.extend(rows);
            grid
        }
        // `rows` are the tiles, the toolbar and the hidden ones
        Some(Subsurface::Arrange {
            mode,
            draft,
            chosen,
            ..
        }) => {
            let mut grid = vec![arrange::header_targets(draft, *chosen, *mode)];

            grid.extend(rows);
            grid
        }
        // typing has no ring
        Some(Subsurface::Password { .. }) => Vec::new(),
    }
}

impl Focus {
    /*
     * the targets of the level this focus is on. Taken from the focus itself, never a stored one,
     * which may be an earlier visit's sub-surface while this visit starts at the top level
     */
    pub fn grid_with_capture(
        &self,
        rows: Vec<Vec<(At, f32)>>,
        stop: bool,
        mute: bool,
    ) -> Vec<Vec<(At, f32)>> {
        grid(self.sub.as_ref(), rows, stop, mute)
    }

    #[cfg(test)]
    pub fn grid(&self, rows: Vec<Vec<(At, f32)>>, stop: bool) -> Vec<Vec<(At, f32)>> {
        self.grid_with_capture(rows, stop, false)
    }

    // a listing sub-surface: its header, then rows that scroll
    pub fn listing(&self) -> bool {
        matches!(
            self.sub,
            Some(
                Subsurface::Wifi | Subsurface::Bluetooth | Subsurface::Audio(_) | Subsurface::Focus
            )
        )
    }

    // this visit's focus; one kept from an earlier visit is over
    pub fn of(&self, visit: u64, held: bool) -> Focus {
        if self.ring.current(visit) {
            self.clone()
        } else {
            Focus {
                ring: Ring::start(visit, held),
                ..Focus::default()
            }
        }
    }

    // the rows above where the ring starts: a sub-surface's header, or the top level's
    fn header(&self, grid: &[Vec<(At, f32)>]) -> usize {
        let top = grid
            .first()
            .is_some_and(|row| row.iter().any(|(at, _)| *at == At::Edit));

        usize::from(self.listing() || top || matches!(self.sub, Some(Subsurface::Arrange { .. })))
    }

    // what the ring shows on in `grid`, none while it hides
    pub fn ring(&self, grid: &[Vec<(At, f32)>]) -> Option<At> {
        self.ring.on(grid, self.header(grid))
    }

    /*
     * the row of `grid` the ring shows in, none while it hides or on a level without one, so a
     * listing scrolls to show it
     */
    pub fn row(&self, grid: &[Vec<(At, f32)>]) -> Option<usize> {
        self.ring.row(grid, self.header(grid))
    }

    // the ring hides, the pointer being what moves now
    pub fn hidden(self) -> Focus {
        Focus {
            ring: self.ring.hidden(),
            ..self
        }
    }

    // into a listing sub-surface, at its top
    pub fn enter(self, sub: Subsurface) -> Focus {
        Focus {
            ring: self.ring.top(),
            sub: Some(sub),
            offset: 0.0,
        }
    }

    pub fn audio_view(mut self, view: audio::View, at: At) -> Focus {
        self.sub = Some(Subsurface::Audio(view));
        self.ring = self.ring.onto(at);
        self
    }

    // into the arrangement of `draft`, its first tile chosen
    pub fn arrange(self, draft: Vec<Placed>) -> Focus {
        Focus {
            ring: self.ring.top(),
            sub: Some(Subsurface::Arrange {
                original: draft.clone(),
                draft,
                chosen: 0,
                mode: arrange::Mode::Edit,
                drag: None,
            }),
            offset: 0.0,
        }
    }

    // the arrangement now `draft`, with `chosen` chosen
    pub fn arranged(mut self, next: Vec<Placed>, index: usize) -> Focus {
        if let Some(Subsurface::Arrange {
            draft,
            chosen,
            mode,
            drag,
            ..
        }) = &mut self.sub
        {
            *draft = next;
            *chosen = index;
            *mode = arrange::Mode::Edit;
            *drag = None;
        }
        self
    }

    pub fn arrange_mode(mut self, next: arrange::Mode) -> Focus {
        if let Some(Subsurface::Arrange {
            draft,
            chosen,
            mode,
            ..
        }) = &mut self.sub
            && let Some(placed) = draft.get(*chosen)
        {
            *mode = next;
            self.ring = self.ring.onto(At::Pick(placed.tile));
        }
        self
    }

    // into the password for `ssid`, typed from nothing
    pub fn into_password(self, ssid: &str) -> Focus {
        Focus {
            sub: Some(Subsurface::Password {
                ssid: ssid.to_owned(),
                secret: Secret::default(),
            }),
            ring: self.ring.onto(At::Network(ssid.to_owned())),
            ..self
        }
    }

    // a level up, the ring on what entered it; a typed password is dropped
    pub fn out(self) -> Focus {
        match &self.sub {
            None => self,
            Some(Subsurface::Wifi) => Focus {
                ring: self.ring.onto(At::Wifi),
                sub: None,
                offset: 0.0,
            },
            Some(Subsurface::Bluetooth) => Focus {
                ring: self.ring.onto(At::Bluetooth),
                sub: None,
                offset: 0.0,
            },
            Some(Subsurface::Audio(view)) => {
                let mut view = *view;
                if let Some(node) = view.picker.take() {
                    self.audio_view(view, At::Route(node))
                } else {
                    Focus {
                        ring: self.ring.onto(At::Audio),
                        sub: None,
                        offset: 0.0,
                    }
                }
            }
            Some(Subsurface::Focus) => Focus {
                ring: self.ring.onto(At::Focus),
                sub: None,
                offset: 0.0,
            },
            Some(Subsurface::Arrange { mode, .. }) if *mode != arrange::Mode::Edit => {
                self.arrange_mode(arrange::Mode::Edit)
            }
            Some(Subsurface::Arrange { .. }) => Focus {
                ring: self.ring.onto(At::Edit),
                sub: None,
                offset: 0.0,
            },
            Some(Subsurface::Password { ssid, .. }) => Focus {
                ring: self.ring.onto(At::Network(ssid.clone())),
                sub: Some(Subsurface::Wifi),
                ..self
            },
        }
    }

    /*
     * the focus after a key and what it asks for, none when the key is not for the Surface. On
     * a level with a ring, a key while the ring hides only shows it where it is, so nothing is
     * pressed that the ring was not seen on
     */
    pub fn step(self, key: Key, grid: &[Vec<(At, f32)>]) -> Option<(Focus, Option<Act>)> {
        if matches!(self.sub, Some(Subsurface::Audio(_)))
            && let Key::Shortcut(digit @ ('1' | '2')) = key
        {
            let direction = if digit == '1' {
                Direction::Output
            } else {
                Direction::Input
            };
            let mut focus = self;
            focus.ring.shown = true;
            return Some((focus, Some(Act::Press(At::Tab(direction)))));
        }

        if let Some(Subsurface::Password { .. }) = self.sub {
            return self.typed(key);
        }

        if let Some(Subsurface::Arrange { drag: Some(_), .. }) = &self.sub {
            let mut focus = self;
            if key == Key::Escape
                && let Some(Subsurface::Arrange {
                    drag: Some(active), ..
                }) = &mut focus.sub
            {
                active.cancelled = true;
            }
            return Some((focus, None));
        }

        if key == Key::Escape {
            return self.sub.is_some().then(|| (self.out(), None));
        }

        let place = self.ring.place(grid, self.header(grid))?;
        let at = grid[place.row][place.column].0.clone();
        let level = at.level();

        let act = match key {
            Key::Enter | Key::Space => Some(Act::Press(at.clone())),
            Key::Left if level => Some(Act::Adjust(at.clone(), 1.0)),
            Key::Right if level => Some(Act::Adjust(at.clone(), -1.0)),
            _ => None,
        };

        // on a level, Left and Right only move it
        let moved = match key {
            Key::Left | Key::Right if level => None,
            _ => moved(place, key, grid),
        };

        if act.is_none() && moved.is_none() {
            return None;
        }

        if let Some(ring) = self.ring.revealed(grid, self.header(grid)) {
            return Some((Focus { ring, ..self }, None));
        }

        let mut focus = self;

        if let Some(moved) = moved {
            focus.ring = focus.ring.onto(grid[moved.row][moved.column].0.clone());

            // the list is the rows after the header
            if focus.listing() {
                let count = grid.len() - 1;
                let shown = moved.row.saturating_sub(1);

                focus.offset = list::ROOMY.reveal(focus.offset, shown, count);
            }
        }

        Some((focus, act))
    }

    // a key on the password: typing it, joining with it, or going back
    fn typed(mut self, key: Key) -> Option<(Focus, Option<Act>)> {
        let Some(Subsurface::Password { secret, .. }) = &mut self.sub else {
            return None;
        };

        let act = match key {
            Key::Character(letter) if secret.len() < MOST_SECRET => {
                secret.push(letter);
                None
            }
            Key::Space if secret.len() < MOST_SECRET => {
                secret.push(' ');
                None
            }
            Key::Character(_) | Key::Space => None,
            Key::Backspace => {
                secret.pop();
                None
            }
            Key::Enter => wifi::fits(secret).then_some(Act::Join),
            Key::Escape => return Some((self.out(), None)),
            _ => return None,
        };

        Some((self, act))
    }
}
