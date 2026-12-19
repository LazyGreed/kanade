use super::*;

// Persistent activities that can lead the Island. An empty preference keeps automatic ordering.
pub const ISLAND_ACTIVITIES: &[&str] = &[
    "timer",
    "recording",
    "dictation",
    "battery",
    "reminder",
    "caffeine",
    "live",
    "media",
];

// a level change shows for 1000-1400 ms
const OSD_TIME: Duration = Duration::from_millis(1200);

// a timing outside this keeps its default: a spring needs some time, and a minute is no glance
pub const SHORTEST: u64 = 1;
pub const LONGEST: u64 = 60_000;
pub const ANIMATION_SPEED: Range = Range {
    least: 25,
    most: 400,
};

// `appearance.scale`, whole percent: 0.8 to 2.0 times each output's own scale
pub const UI_SCALE: Range = Range {
    least: 80,
    most: 200,
};

// `notifications.sound_volume`, whole percent: 0 is no sound, 100 the file's own level
pub const SOUND_VOLUME: Range = Range {
    least: 0,
    most: 100,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub island: Timings,

    // how long the OSD and a workspace switch on the island show
    pub osd: Duration,

    // legacy `theme.palette`, accepted for old configs but no longer used
    pub palette: Option<String>,

    // how the time reads at Rest
    pub clock: Hours,

    // the Modules turned off, each once
    pub off: Vec<&'static str>,

    // `windows.apps`: an app id to the `.desktop` file id its windows belong to
    pub apps: BTreeMap<String, String>,

    // `gestures`: gesture name to the Kanade verb it runs
    pub gestures: BTreeMap<String, String>,

    // `dock.pinned`: the `.desktop` file ids the Dock keeps, in its order
    pub pinned: Vec<String>,

    // `wallpaper.directory`: where the Launcher finds wallpapers, else ~/Pictures/Wallpapers
    pub wallpapers: Option<String>,
    pub wallpaper_collections: Option<String>,
    pub wallpaper_density: &'static str,

    // `wallpaper.transition` and `wallpaper.transition_duration`: how awww moves to a new wallpaper
    pub transition: Transition,

    // a wallpaper picked in the shell is set on the monitor it was picked on, or on all of them
    pub wallpaper_per_monitor: bool,

    // `wallpaper.moving`: an animated GIF or APNG is drawn by the shell rather than left to awww,
    // which shows its first picture
    pub wallpaper_moving: bool,
    pub wallpaper_parallax: bool,
    pub wallpaper_gradient: bool,
    pub wallpaper_glow: bool,

    // `calendar.paths`: the iCalendar files and directories the calendar reads, else the default
    // directory
    pub calendars: Vec<String>,
    pub week_start: &'static str,

    // `calendar.reminder`: minutes before an event without alarms of its own that it is reminded
    // of, 0 for none
    pub reminder: u32,

    // `calendar.subscriptions`: the https:// addresses of public iCalendar feeds, `webcal://` read
    // as `https://`. One may hold a secret: never logged, nor shown in `status`
    pub subscriptions: Vec<String>,

    // `calendar.subscription_interval`: minutes between fetches of each feed
    pub subscription_interval: u32,

    // `weather.location`: where the weather is for; none fetches nothing
    pub location: Option<Location>,

    // `weather.place`: the location's name, as the Weather Surface titles it
    pub place: Option<String>,

    // `weather.units`: how the Weather Surface reads temperatures and speeds
    pub units: Units,

    // `brightness.backend`: what sets the screen's brightness
    pub brightness_backend: Backend,

    // `appearance.*`: what the bodies are made of, and how they move
    pub appearance: Appearance,

    // `animation.speed`: a global multiplier for animation durations
    pub animation_speed: u32,
    pub custom_motion: bool,
    pub spring_damping: u32,

    // `island.*`: where the Island sits, and how large it grows
    pub island_place: Placement,
    pub largest: Largest,

    // `dock.*`: where the Dock sits, and how its icons grow under the pointer
    pub dock_place: Placement,
    pub magnify: Magnify,
    pub dock_size: DockSize,
    pub merge: Merge,

    // `shell.*`: the combined shell's placement, or the separate Island and Dock
    pub shell: ShellConfig,

    // `rest.*`: what an idle Island shows
    pub rest: Rest,

    // `bar.*`: the Island's small forms drawn as a bar along its edge
    pub bar: Bar,

    // `media.visualizer`
    pub visualizer: Visualizer,
    pub artwork_shape: &'static str,

    // `media.lyrics`
    pub lyrics: LyricsSource,

    // `ui.describe`
    pub ui_describe: UiDescribe,

    // `lock.backdrop`
    pub lock_backdrop: LockBackdrop,
    pub lock_media: LockMedia,
    pub lock_clock_size: u32,
    pub lock_placement: &'static str,
    pub lock_clock_layout: &'static str,
    pub lock_widgets: &'static str,
    pub lock_avatar: bool,
    pub lock_depth: bool,
    pub lock_animated: bool,
    pub lock_spectrum: bool,

    // `lock.pam_service`, none being the default service (`lock::PAM`)
    pub lock_pam: Option<String>,

    // `lock.grace`, whole seconds; 0 is none
    pub lock_grace: u32,

    // `sddm.theme`, none being Kanade's own
    pub sddm_theme: Option<String>,

    // `sddm.background`
    pub sddm_background: SddmBackground,

    // `sddm.background_path`
    pub sddm_background_path: Option<String>,

    // `sddm.surface`, `#rrggbb`, none being the theme's
    pub sddm_surface: Option<String>,

    // `sddm.blur`, pixels
    pub sddm_blur: u32,

    // `sddm.dim`, whole percent
    pub sddm_dim: u32,

    // `sddm.sync`
    pub sddm_sync: bool,

    // `privacy.indicators`
    pub privacy_indicators: bool,
    pub clipboard_exclude: Option<String>,

    pub island_layout: &'static str,
    pub island_priorities: Vec<String>,

    // `island.wheel`
    pub island_wheel: bool,

    // `island.device_events`
    pub device_events: bool,

    // `launcher.actions`: the apps' Desktop Actions are rows of the Launcher
    pub launcher_actions: bool,

    // `launcher.commands`: Kanade's own verbs, like Toggle Caffeine, are rows of the Launcher
    pub launcher_commands: bool,

    // `launcher.style`: the Island's own Surface, or a layer window of its own
    pub launcher_style: LauncherStyle,

    // `launcher.quicklinks`: user shortcuts the Launcher lists (a URL or an argv list)
    pub quicklinks: Vec<Quicklink>,

    // `settings.health_notice`: the one-time first-start Peek of checks that need attention
    pub health_notice: bool,

    // `idle.*`: after how long idle each stage fires
    pub idle: Stages,

    // `banners.entrance`
    pub entrance: Entrance,

    // `notifications.sound`: a notification arriving plays a sound
    pub notification_sound: bool,

    // `notifications.fullscreen_silence`: quiet Banners wait while a fullscreen window covers the
    // focused output, and no notification sound plays
    pub notification_fullscreen_silence: bool,

    // `notifications.sound_file`, `sound_low`, `sound_normal`, `sound_critical`, `sound_volume`
    pub notification_sounds: Sounds,

    // `notifications.rules`: what a notification does, by the first rule matching it
    pub notification_rules: Vec<Rule>,

    // `osd.layout`: a keyboard layout switch shows as an OSD
    pub osd_layout: bool,
    // `desk.clock`: the Desk clock shows on the desktop
    pub desk_clock: bool,
    // `desk.clock_corner`: where on each output the Desk stands, the clock and the media buttons
    pub desk_clock_corner: Corner,
    // `desk.media`: the player's previous, play-pause and next buttons on the Desk
    pub desk_media: bool,
    // `desk.weather`: temperature and condition on the Desk, from the weather Service
    pub desk_weather: bool,
    // `desk.agenda`: the next event's time on the Desk
    pub desk_agenda: bool,
    // `desk.agenda_titles`: the next event's title, off so the agenda line has no title
    pub desk_agenda_titles: bool,
    // `desk.media_titles`: the track's title and artist on the Desk
    pub desk_media_titles: bool,
    // `desk.notes`: the notes card under the Desk's lines, typed in place
    pub desk_notes: bool,
    // `desk.resources`: CPU and memory usage on the Desk
    pub desk_resources: bool,
    // `desk.edit`: expose move and resize handles on plugin widgets
    pub desk_edit: bool,
    // `desk.place`: where each face stands on an output, in px from its top left corner; a face
    // given none stands in the corner `desk_clock_corner` says
    pub desk_place: BTreeMap<&'static str, Spot>,
    // `screen-time.limit`: focused minutes before one notice that day; 0 is off
    pub screen_time_limit: Duration,
    // `screen-time.titles`: keep the focused window's title in the private file; off
    pub screen_time_titles: bool,
    // `live.stale`: how long a live Activity lasts without a word from its program
    pub live_stale: Duration,
    // `battery.*`: when a draining battery shows, and what a critical one does
    pub battery: Battery,

    // `night-light.*`: when and how warm the screen turns
    pub night_light: NightLight,

    // `focus.*`: what Focus turns on
    pub focus: Focus,

    // `dictate.*`: where a dictation's text goes
    pub dictate: Dictate,

    // `recording.*`: how a screen recording is encoded
    pub recording: Recording,

    // `capture.annotate`: a screenshot `capture screenshot` saved opens in the editor
    pub capture_annotate: bool,

    // `controls.tiles`: which switches the Controls Surface shows, in order and size
    pub tiles: Vec<Placed>,
    // `timer.pomodoro.*`: what `kanade timer pomodoro` runs when not told
    pub pomodoro: Pomodoro,

    // `hooks.*`: the commands run on an event
    pub hooks: Commands,

    // `output."<name>"`: each output's overrides of the keys marked per output, by output name
    pub outputs: BTreeMap<String, Output>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Appearance {
    // Settings' and apps' tone; the Island, Dock and Banners follow `finish` whatever it is
    pub tone: Tone,
    pub tone_mode: ToneMode,
    pub light_at: Option<DayTime>,
    pub dark_at: Option<DayTime>,
    pub profile: Profile,
    pub profile_mode: ToneMode,
    pub day_profile: Profile,
    pub night_profile: Profile,
    pub opacity: u32,
    pub spacing: u32,
    pub radius: u32,
    pub blur_enabled: bool,
    pub icon_theme: Option<String>,
    pub cursor_theme: Option<String>,
    pub shape: Corners,
    pub accent: Accent,
    pub custom_accent: Option<String>,
    pub surface: Option<String>,
    pub foreground: Option<String>,
    pub gradient_end: Option<String>,
    pub gradient_angle: u32,
    pub noise: u32,
    pub ambient: u32,
    pub app_overrides: String,
    pub high_contrast: bool,
    // Choices before automation, presets and higher contrast.
    pub(super) requested: Option<Requested>,

    // what the Island, Dock and Banners are made of
    pub finish: Finish,

    // frosted glass density when `finish = "blur"`
    pub glass_tint: GlassTint,

    // share the tone with supported desktop, GTK, Qt and Zen appearance adapters
    pub sync: bool,

    // the family every label is set in, else Open Sauce One
    pub font: Option<String>,

    // follow the desktop's reduced motion and higher contrast
    pub accessibility: bool,

    // the UI scale in percent, on top of each output's own scale
    pub scale: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Requested {
    pub tone: Tone,
    pub profile: Profile,
    pub finish: Finish,
    pub shape: Corners,
    pub accent: Accent,
}

impl Appearance {
    // the multiplier the runtime scales the whole UI by
    pub fn ui_scale(&self) -> f32 {
        self.scale.clamp(UI_SCALE.least, UI_SCALE.most) as f32 / 100.0
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            tone: Tone::default(),
            tone_mode: ToneMode::default(),
            light_at: None,
            dark_at: None,
            profile: Profile::default(),
            profile_mode: ToneMode::Manual,
            day_profile: Profile::Notebook,
            night_profile: Profile::Studio,
            opacity: 100,
            spacing: 100,
            radius: 0,
            blur_enabled: true,
            icon_theme: None,
            cursor_theme: None,
            shape: Corners::default(),
            accent: Accent::default(),
            custom_accent: None,
            surface: None,
            foreground: None,
            gradient_end: None,
            gradient_angle: 0,
            noise: 0,
            ambient: 0,
            app_overrides: String::new(),
            high_contrast: false,
            requested: None,
            finish: Finish::default(),
            glass_tint: GlassTint::default(),
            sync: false,
            font: None,
            accessibility: true,
            scale: 100,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShellConfig {
    pub mode: ShellMode,
    pub interaction_volume: u32,
    pub anchor: Anchor,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            mode: ShellMode::Separate,
            interaction_volume: 0,
            anchor: Anchor::default(),
        }
    }
}

// `island.width` and `island.height`: the largest body, which the Surfaces with a list grow to
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Largest {
    pub width: u32,
    pub height: u32,
}

impl Largest {
    pub const WIDTH: Range = Range {
        least: 520,
        most: 800,
    };
    pub const HEIGHT: Range = Range {
        least: 330,
        most: 600,
    };

    pub fn shape(self) -> Shape {
        geometry::largest(self.width as f32, self.height as f32)
    }
}

impl Default for Largest {
    fn default() -> Self {
        Largest {
            width: geometry::DEFAULT_LARGEST.width as u32,
            height: geometry::DEFAULT_LARGEST.height as u32,
        }
    }
}

// an inclusive numeric range used by bounded settings
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub least: u32,
    pub most: u32,
}

// what an idle Island shows, and what its Peek shows
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rest {
    // the time
    pub clock: bool,

    // the battery's percent after the time
    pub battery: bool,

    // the Peek of the time: the date always, these if set
    pub peek_battery: bool,
    pub weather: bool,
    pub agenda: bool,
}

impl Default for Rest {
    fn default() -> Self {
        Rest {
            clock: true,
            battery: false,
            peek_battery: true,
            weather: true,
            agenda: true,
        }
    }
}

impl Rest {
    // nothing to show at Rest: the Island then hides as `island.autohide` does
    pub fn bare(self, battery: bool) -> bool {
        !self.clock && !(self.battery && battery)
    }
}

/*
 * `bar.*`: whether the Island's small forms draw as a bar along the edge instead of a pill around
 * their content, and how much of the output that bar spans. Off, the Island is as it was
 */
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub on: bool,

    // the share of the output's width the bar spans, whole percent
    pub width: u32,
}

impl Bar {
    pub const WIDTH: Range = Range {
        least: 30,
        most: 100,
    };
}

impl Default for Bar {
    fn default() -> Self {
        Bar {
            on: false,
            width: 100,
        }
    }
}

impl Config {
    pub fn island_placement(&self) -> Placement {
        let mut place = self.island_place;
        if self.shell.mode == ShellMode::Combined {
            place.anchor = self.shell.anchor;
        }
        place
    }

    pub fn dock_placement(&self) -> Placement {
        let mut place = self.dock_place;
        if self.shell.mode == ShellMode::Combined {
            place.anchor = self.shell.anchor;
        }
        place
    }

    pub fn animation_duration(&self, duration: Duration) -> Duration {
        scale_animation(duration, self.animation_speed)
    }

    // only transitions scale; the pointer's hover and leave delays keep their meaning
    pub fn animation_timings(&self) -> Timings {
        let mut timings = self.island;
        // Give the critically damped spring more travel time. Playful reaches
        // the target sooner to leave room for its longer rebound.
        let response = match timings.motion {
            Mode::Reduced => 1.0,
            Mode::Spring if self.custom_motion => 1.0,
            Mode::Spring => match Bounce::of(timings.damping) {
                Bounce::Bouncy => 1.0,
                Bounce::Smooth => 1.15,
                Bounce::Snappy => 0.8,
                Bounce::Playful => 0.9,
            },
        };
        let transition = |duration: Duration| self.animation_duration(duration.mul_f64(response));
        timings.expand = transition(timings.expand);
        timings.surface_change = transition(timings.surface_change);
        timings.collapse = transition(timings.collapse);
        timings.reduced_fade = self.animation_duration(REDUCED_FADE);
        timings
    }

    pub fn off(&self, module: &str) -> bool {
        self.off.contains(&module)
    }

    // what Rest and its Peek show on each of these outputs, the global setting while none is known
    pub fn rests<'a>(&self, outputs: impl IntoIterator<Item = &'a str>) -> Vec<Rest> {
        let mut rests: Vec<Rest> = outputs
            .into_iter()
            .map(|output| self.on(output).rest)
            .collect();

        if rests.is_empty() {
            rests.push(self.rest);
        }

        rests
    }

    // the config of one output: the global one with that output's overrides over it
    pub fn on(&self, output: &str) -> Cow<'_, Config> {
        let Some(over) = self.outputs.get(output) else {
            return Cow::Borrowed(self);
        };

        let mut config = self.clone();
        if let Some(requested) = self.appearance.requested {
            config.appearance.finish = requested.finish;
            config.appearance.apply_profile();
        }
        for setting in settings().filter(|setting| over.keys.contains(&setting.key)) {
            setting.kind.copy(&over.values, &mut config);
        }

        // read_applied resolves desktop and environment preferences on the shared config.
        // A display may request less motion, but cannot undo those preferences.
        if over.keys.contains(&"reduced_motion")
            && (self.island.motion == Mode::Reduced
                || runtime::motion(env::var_os("KANADE_REDUCED_MOTION").as_deref()).is_some())
        {
            config.island.motion = self.island.motion;
        }
        config.appearance.apply_contrast();
        Cow::Owned(config)
    }
}

// a whole number in a range, in a unit the docs and Settings name
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Count {
    pub range: Range,

    // after the number, like `min`, and what a value must be, like `whole minutes`
    pub unit: &'static str,
    pub expected: &'static str,
}

// a pomodoro's focus, break and long break in minutes, and the focus rounds before a long break
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pomodoro {
    pub work: u32,
    pub short: u32,
    pub long: u32,
    pub rounds: u32,
}

impl Pomodoro {
    pub(super) const MINUTES: Count = Count {
        range: Range {
            least: 1,
            most: 180,
        },
        unit: "min",
        expected: "whole minutes",
    };
    pub const ROUNDS: Count = Count {
        range: Range { least: 1, most: 12 },
        unit: "rounds",
        expected: "whole rounds",
    };
}

impl Default for Pomodoro {
    fn default() -> Self {
        Pomodoro {
            work: 25,
            short: 5,
            long: 15,
            rounds: 4,
        }
    }
}

/*
 * how the shell or awww moves to a new wallpaper,
 * and how long it takes, which awww's own "simple" fade ignores
 */
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transition {
    pub kind: &'static str,
    pub duration: Duration,
}

impl Transition {
    pub const KINDS: &[&str] = &[
        "simple",
        "fade",
        "wipe",
        "grow",
        "outer",
        "random",
        "contagion",
        "outline",
        "ripple",
        "liquid",
        "ink",
        "pixelate",
        "burn",
        "depth",
    ];

    // those that grow or shrink a circle, from where the wallpaper was chosen; awww's "random" may
    // pick one, and ignores the point when it picks another
    pub fn circle(self) -> bool {
        matches!(
            self.kind,
            "grow"
                | "outer"
                | "random"
                | "contagion"
                | "outline"
                | "ripple"
                | "liquid"
                | "ink"
                | "pixelate"
                | "burn"
                | "depth"
        )
    }
}

impl Default for Transition {
    fn default() -> Self {
        Transition {
            kind: "simple",
            duration: Duration::from_millis(1000),
        }
    }
}

// one output's overrides: the keys it sets, and their values in a config of their own
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Output {
    pub(super) keys: Vec<&'static str>,
    pub(super) values: Box<Config>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            island: Timings::default(),
            osd: OSD_TIME,
            palette: None,
            clock: Hours::default(),
            // idle locking is hypridle's until this Module is turned on; dictation sends
            // audio to Google, so it is the user's choice
            off: vec!["dictation", "idle", "screen-time"],
            apps: BTreeMap::new(),
            gestures: BTreeMap::new(),
            pinned: Vec::new(),
            wallpapers: None,
            wallpaper_collections: None,
            wallpaper_density: "balanced",
            transition: Transition::default(),
            wallpaper_per_monitor: true,
            wallpaper_moving: false,
            wallpaper_parallax: false,
            wallpaper_gradient: false,
            wallpaper_glow: false,
            calendars: Vec::new(),
            week_start: "monday",
            reminder: 0,
            subscriptions: Vec::new(),
            subscription_interval: 60,
            location: None,
            place: None,
            units: Units::default(),
            brightness_backend: Backend::default(),
            appearance: Appearance::default(),
            animation_speed: 100,
            custom_motion: false,
            spring_damping: 69,
            island_place: Placement {
                anchor: Anchor::default(),
                autohide: false,
                reserve: false,
            },
            largest: Largest::default(),
            dock_place: Placement {
                anchor: Anchor::BOTTOM,
                autohide: false,
                reserve: true,
            },
            magnify: Magnify::default(),
            dock_size: DockSize::default(),
            merge: Merge::default(),
            shell: ShellConfig::default(),
            rest: Rest::default(),
            bar: Bar::default(),
            visualizer: Visualizer::default(),
            artwork_shape: "theme",
            lyrics: LyricsSource::default(),
            ui_describe: UiDescribe::default(),
            lock_backdrop: LockBackdrop::default(),
            lock_media: LockMedia::default(),
            lock_clock_size: u32::from(kanade_lock::Preferences::default().clock_px),
            lock_placement: "auto",
            lock_clock_layout: "classic",
            lock_widgets: "none",
            lock_avatar: true,
            lock_depth: false,
            lock_animated: false,
            lock_spectrum: false,
            lock_pam: None,
            lock_grace: 0,
            sddm_theme: None,
            sddm_background: SddmBackground::default(),
            sddm_background_path: None,
            sddm_surface: None,
            sddm_blur: 32,
            sddm_dim: 33,
            sddm_sync: false,
            privacy_indicators: true,
            clipboard_exclude: None,
            island_layout: "auto",
            island_priorities: Vec::new(),
            island_wheel: true,
            device_events: true,
            launcher_actions: true,
            launcher_commands: true,
            launcher_style: LauncherStyle::default(),
            quicklinks: Vec::new(),
            health_notice: true,
            idle: Stages {
                dim: Some(Duration::from_secs(270)),
                lock: Some(Duration::from_secs(300)),
                screen_off: Some(Duration::from_secs(330)),
                suspend: None,
            },
            entrance: Entrance::default(),
            notification_sound: false,
            notification_fullscreen_silence: true,
            notification_sounds: Sounds::default(),
            notification_rules: Vec::new(),
            osd_layout: true,
            desk_clock: false,
            desk_clock_corner: Corner::default(),
            desk_media: false,
            desk_weather: false,
            desk_agenda: false,
            desk_agenda_titles: false,
            desk_media_titles: false,
            desk_notes: false,
            desk_resources: false,
            desk_edit: false,
            desk_place: BTreeMap::new(),
            screen_time_limit: Duration::ZERO,
            screen_time_titles: false,
            live_stale: Duration::from_secs(30 * 60),
            battery: Battery::default(),
            night_light: NightLight::default(),
            focus: Focus::default(),
            dictate: Dictate::default(),
            recording: Recording::default(),
            capture_annotate: false,
            tiles: tiles::DEFAULT.to_vec(),
            pomodoro: Pomodoro::default(),
            hooks: Commands::default(),
            outputs: BTreeMap::new(),
        }
    }
}

// `battery.*`, in percent of a full battery
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    // at or below, a draining battery shows
    pub low: u32,

    // at or below, it preempts and `critical_action` counts down; never above `low`
    pub critical: u32,

    // what a critical battery asks of logind after a countdown, none for nothing
    pub critical_action: CriticalAction,
}

impl Battery {
    pub const LOW: Range = Range { least: 5, most: 50 };
    pub const CRITICAL: Range = Range { least: 2, most: 30 };

    // `critical` as it counts: one above `low` is `low`, so a battery is never critical yet not low
    pub fn critical(self) -> u32 {
        self.critical.min(self.low)
    }
}

impl Default for Battery {
    fn default() -> Self {
        Battery {
            low: 20,
            critical: 10,
            critical_action: CriticalAction::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CriticalAction {
    #[default]
    None,
    Suspend,
    Hibernate,
    PowerOff,
}

impl CriticalAction {
    pub const NAMES: &[&str] = &["none", "suspend", "hibernate", "poweroff"];

    pub fn name(self) -> &'static str {
        match self {
            CriticalAction::None => "none",
            CriticalAction::Suspend => "suspend",
            CriticalAction::Hibernate => "hibernate",
            CriticalAction::PowerOff => "poweroff",
        }
    }

    pub fn named(name: &str) -> CriticalAction {
        match name {
            "suspend" => CriticalAction::Suspend,
            "hibernate" => CriticalAction::Hibernate,
            "poweroff" => CriticalAction::PowerOff,
            _ => CriticalAction::None,
        }
    }
}

// `focus.*`: the pieces `kanade focus on` turns on, each restored by `off`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Focus {
    pub dnd: bool,
    pub caffeine: bool,
    pub night_light: bool,

    // `focus.auto` has `cast`: a screen cast turns Focus on, and off again when it ends
    pub cast: bool,
}

impl Default for Focus {
    fn default() -> Self {
        Focus {
            dnd: true,
            caffeine: true,
            night_light: false,
            cast: false,
        }
    }
}

// `brightness.backend`: the backlight, an external monitor over DDC/CI, or the first there is
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Backend {
    #[default]
    Auto,
    Backlight,
    Ddc,
}

impl Backend {
    pub const NAMES: &[&str] = &["auto", "backlight", "ddcci"];

    pub fn name(self) -> &'static str {
        match self {
            Backend::Auto => "auto",
            Backend::Backlight => "backlight",
            Backend::Ddc => "ddcci",
        }
    }

    pub fn named(name: &str) -> Backend {
        match name {
            "backlight" => Backend::Backlight,
            "ddcci" => Backend::Ddc,
            _ => Backend::Auto,
        }
    }
}

// `recording.*`
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Recording {
    pub quality: Quality,
    pub encoder: Preference,

    // the DRM render node VA-API encodes on, none to find one
    pub device: Option<String>,
}

// `recording.quality`: how much of the picture is kept, as one choice for every encoder
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    Low,
    Medium,
    #[default]
    High,
    Max,
}

impl Quality {
    pub const NAMES: &[&str] = &["low", "medium", "high", "max"];

    pub fn name(self) -> &'static str {
        match self {
            Quality::Low => "low",
            Quality::Medium => "medium",
            Quality::High => "high",
            Quality::Max => "max",
        }
    }

    pub fn named(name: &str) -> Quality {
        match name {
            "low" => Quality::Low,
            "medium" => Quality::Medium,
            "max" => Quality::Max,
            _ => Quality::High,
        }
    }
}

// `recording.encoder`: what to encode with, or `Auto` to find what works
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Preference {
    #[default]
    Auto,
    Vaapi,
    Nvenc,
    Software,
}

impl Preference {
    pub const NAMES: &[&str] = &["auto", "vaapi", "nvenc", "software"];

    pub fn name(self) -> &'static str {
        match self {
            Preference::Auto => "auto",
            Preference::Vaapi => "vaapi",
            Preference::Nvenc => "nvenc",
            Preference::Software => "software",
        }
    }

    pub fn named(name: &str) -> Preference {
        match name {
            "vaapi" => Preference::Vaapi,
            "nvenc" => Preference::Nvenc,
            "software" => Preference::Software,
            _ => Preference::Auto,
        }
    }
}

// `dictate.*`
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dictate {
    pub insert: Insertion,

    // app ids whose windows only ever get the text on the clipboard
    pub never_in: Vec<String>,
}

// how a dictation's text reaches the window in front
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Insertion {
    // on the clipboard, for the user to paste
    #[default]
    Copy,

    // on the clipboard, then the paste chord (Ctrl+V) sent to the focused window
    Paste,

    // typed into the focused window, key by key
    Type,
}

impl Insertion {
    pub const NAMES: &[&str] = &["copy", "paste", "type"];

    pub fn name(self) -> &'static str {
        match self {
            Insertion::Copy => "copy",
            Insertion::Paste => "paste",
            Insertion::Type => "type",
        }
    }

    pub fn named(name: &str) -> Insertion {
        match name {
            "paste" => Insertion::Paste,
            "type" => Insertion::Type,
            _ => Insertion::Copy,
        }
    }
}

// `night-light.*`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NightLight {
    pub mode: NightMode,

    // how warm the screen turns, in kelvin
    pub temperature: u32,

    // when it warms and cools again, both set or the location's sun is the schedule
    pub sunset: Option<DayTime>,
    pub sunrise: Option<DayTime>,
}

impl NightLight {
    pub const TEMPERATURE: Range = Range {
        least: 1000,
        most: 6500,
    };
}

impl Default for NightLight {
    fn default() -> Self {
        NightLight {
            mode: NightMode::Off,
            temperature: 4000,
            sunset: None,
            sunrise: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NightMode {
    #[default]
    Off,

    // warm all day
    On,

    // warm from sunset to sunrise
    Schedule,
}

impl NightMode {
    pub const NAMES: &[&str] = &["off", "on", "schedule"];

    pub fn name(self) -> &'static str {
        match self {
            NightMode::Off => "off",
            NightMode::On => "on",
            NightMode::Schedule => "schedule",
        }
    }

    pub fn named(name: &str) -> NightMode {
        match name {
            "on" => NightMode::On,
            "schedule" => NightMode::Schedule,
            _ => NightMode::Off,
        }
    }
}

// a time of day, `HH:MM` on a 24 hour clock
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DayTime {
    pub hour: u8,
    pub minute: u8,
}

impl DayTime {
    pub(super) const EXPECTED: &str = "expected a time as \"HH:MM\", 00:00 to 23:59";

    pub fn parse(text: &str) -> Result<DayTime, String> {
        let number = |text: &str| {
            (text.len() == 2 && text.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| text.parse::<u8>().ok())
                .flatten()
        };

        text.trim()
            .split_once(':')
            .and_then(|(hour, minute)| Some((number(hour)?, number(minute)?)))
            .filter(|&(hour, minute)| hour < 24 && minute < 60)
            .map(|(hour, minute)| DayTime { hour, minute })
            .ok_or_else(|| String::from(DayTime::EXPECTED))
    }
}

impl std::fmt::Display for DayTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

// a point on the Earth, in degrees, north and east positive
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Location {
    pub latitude: f64,
    pub longitude: f64,
}

impl Location {
    pub(super) const EXPECTED: &str = "expected [latitude, longitude] in degrees";

    // `[latitude, longitude]`, each in range
    pub(super) fn read(value: &Value) -> Result<Location, String> {
        let degrees = |value: &Value| {
            value
                .as_float()
                .or(value.as_integer().map(|int| int as f64))
        };

        match value.as_array().map(Vec::as_slice) {
            Some([latitude, longitude]) => match (degrees(latitude), degrees(longitude)) {
                (Some(latitude), Some(longitude)) => Location::new(latitude, longitude),
                _ => Err(String::from(Location::EXPECTED)),
            },
            _ => Err(String::from(Location::EXPECTED)),
        }
    }

    // `latitude, longitude` as typed into Settings, as a TOML value
    pub fn parse(text: &str) -> Result<Value, String> {
        let degrees = |text: &str| text.trim().parse::<f64>().ok();

        let (latitude, longitude) = text
            .split_once(',')
            .and_then(|(latitude, longitude)| Some((degrees(latitude)?, degrees(longitude)?)))
            .ok_or("expected latitude, longitude in degrees")?;

        Location::new(latitude, longitude).map(|location| location.value())
    }

    pub fn new(latitude: f64, longitude: f64) -> Result<Location, String> {
        if !(-90.0..=90.0).contains(&latitude) {
            return Err(format!("latitude {latitude} is outside -90 to 90"));
        }
        if !(-180.0..=180.0).contains(&longitude) {
            return Err(format!("longitude {longitude} is outside -180 to 180"));
        }

        Ok(Location {
            latitude,
            longitude,
        })
    }

    pub fn value(self) -> Value {
        Value::Array(vec![
            Value::Float(self.latitude),
            Value::Float(self.longitude),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_motion_overrides_keep_other_outputs_and_shared_delays_intact() {
        let mut config = Config::default();
        let table = r#"
            animation.damping = 86
            [output."DP.1"]
            animation.speed = 200
            appearance.motion = "custom"
            reduced_motion = false
        "#
        .parse::<toml::Table>()
        .unwrap();
        let problems = apply_table(&mut config, &table);
        assert!(problems.is_empty(), "{problems:?}");
        let shared = config.animation_timings();
        let local = config.on("DP.1").animation_timings();
        assert_eq!(local.damping, 0.86);
        assert_eq!(local.expand, shared.expand / 2);
        assert_eq!(local.hover, shared.hover);
        assert_eq!(local.grace, shared.grace);
        assert_eq!(config.on("DP-2").animation_timings(), shared);
        config.island.motion = Mode::Reduced;
        let local = config.on("DP.1").animation_timings();
        assert_eq!(local.motion, Mode::Reduced);
        assert_eq!(local.reduced_fade, shared.reduced_fade / 2);
    }

    #[test]
    fn spring_character_scales_only_normal_transitions_at_the_selected_speed() {
        let ms = Duration::from_millis;
        let mut config = Config {
            animation_speed: 200,
            island: Timings {
                expand: ms(200),
                surface_change: ms(240),
                collapse: ms(160),
                ..Timings::default()
            },
            ..Config::default()
        };
        for (bounce, expand, change, collapse) in [
            (Bounce::Bouncy, 100, 120, 80),
            (Bounce::Smooth, 115, 138, 92),
            (Bounce::Snappy, 80, 96, 64),
            (Bounce::Playful, 90, 108, 72),
        ] {
            config.island.damping = bounce.damping();
            config.island.motion = Mode::Spring;
            assert_eq!(
                config.animation_timings(),
                Timings {
                    expand: ms(expand),
                    surface_change: ms(change),
                    collapse: ms(collapse),
                    reduced_fade: ms(40),
                    ..config.island
                }
            );

            config.island.motion = Mode::Reduced;
            let reduced = config.animation_timings();
            assert_eq!(reduced.expand, ms(100));
            assert_eq!(reduced.for_motion(reduced.expand), ms(40));
        }
    }
}
