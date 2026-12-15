use super::super::*;

pub const TIMER: &[Setting] = &[
    Setting {
        key: "timer.pomodoro.work",
        label: "Focus",
        help: "how long a pomodoro's focus lasts, unless `kanade timer pomodoro` says",
        kind: Kind::Count(
            Pomodoro::MINUTES,
            Field {
                get: |config| config.pomodoro.work,
                set: |config, minutes| config.pomodoro.work = minutes,
            },
        ),
        tail: Tail {
            hint: Some("Length of a focus round"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timer.pomodoro.break",
        label: "Break",
        help: "how long the break after a focus lasts",
        kind: Kind::Count(
            Pomodoro::MINUTES,
            Field {
                get: |config| config.pomodoro.short,
                set: |config, minutes| config.pomodoro.short = minutes,
            },
        ),
        tail: Tail {
            hint: Some("Break after a focus round"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timer.pomodoro.long_break",
        label: "Long break",
        help: "how long the break after the last round's focus lasts",
        kind: Kind::Count(
            Pomodoro::MINUTES,
            Field {
                get: |config| config.pomodoro.long,
                set: |config, minutes| config.pomodoro.long = minutes,
            },
        ),
        tail: Tail {
            hint: Some("Break after the last round"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timer.pomodoro.rounds",
        label: "Rounds",
        help: "how many focus rounds come before a long break",
        kind: Kind::Count(
            Pomodoro::ROUNDS,
            Field {
                get: |config| config.pomodoro.rounds,
                set: |config, rounds| config.pomodoro.rounds = rounds,
            },
        ),
        tail: Tail {
            hint: Some("Focus rounds before the long break"),
            ..Tail::DEFAULT
        },
    },
];

pub const CALENDAR: &[Setting] = &[
    Setting {
        key: "calendar.week_start",
        label: "First day of the week",
        help: "Start each calendar row on Monday or Sunday",
        kind: Kind::Choice(
            Choices::named(&["monday", "sunday"]),
            Field {
                get: |config| config.week_start,
                set: |config, name| config.week_start = name,
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "calendar.paths",
        label: "Calendar files",
        help: "iCalendar (.ics) files and directories of them, read recursively, else \
           $XDG_DATA_HOME/calendars",
        kind: Kind::Paths(Field {
            get: |config| config.calendars.clone(),
            set: |config, calendars| config.calendars = calendars,
        }),
        tail: Tail {
            hint: Some("Calendar files and folders to read"),
            example: Some("[\"~/.local/share/calendars\", \"~/Documents/holidays.ics\"]"),
            ..Tail::DEFAULT
        },
    },
];

// the longest lead `calendar.reminder` takes, a week
pub const REMINDER: Range = Range {
    least: 0,
    most: 7 * 24 * 60,
};

pub const REMINDERS: &[Setting] = &[Setting {
    key: "calendar.reminder",
    label: "Default reminder",
    help: "minutes before a timed event with no reminders of its own to remind of it, 0 for none",
    kind: Kind::Minutes(
        REMINDER,
        Field {
            get: |config| Duration::from_secs(u64::from(config.reminder) * 60),
            set: |config, lead| {
                config.reminder = u32::try_from(lead.as_secs() / 60).unwrap_or(u32::MAX)
            },
        },
    ),
    tail: Tail {
        hint: Some("Minutes ahead to remind of an event; 0 for none"),
        ..Tail::DEFAULT
    },
}];

// how many feeds `calendar.subscriptions` takes
pub const FEEDS: usize = 16;

pub(in crate::config) const FEEDS_EXPECTED: &str =
    "expected a list of https:// or webcal:// addresses";

// how often a feed is fetched: from half an hour to a day
pub const SUBSCRIPTION_INTERVAL: Range = Range {
    least: 30,
    most: 24 * 60,
};

pub const SUBSCRIPTIONS: &[Setting] = &[
    Setting {
        key: "calendar.subscriptions",
        label: "Subscriptions",
        help: "https:// (or webcal://) addresses of public iCalendar feeds, fetched into read-only \
               calendars; an address may hold a secret, so none is logged or shown",
        kind: Kind::Urls(Field {
            get: |config| config.subscriptions.clone(),
            set: |config, urls| config.subscriptions = urls,
        }),
        tail: Tail {
            hint: Some("Add a calendar feed address, then Enter"),
            example: Some(
                "[\"https://example.org/holidays.ics\", \"webcal://example.org/team.ics\"]",
            ),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "calendar.subscription_interval",
        label: "Subscription interval",
        help: "minutes between fetches of each subscription, at least 30",
        kind: Kind::Minutes(
            SUBSCRIPTION_INTERVAL,
            Field {
                get: |config| Duration::from_secs(u64::from(config.subscription_interval) * 60),
                set: |config, every| {
                    config.subscription_interval =
                        u32::try_from(every.as_secs() / 60).unwrap_or(u32::MAX)
                },
            },
        ),
        tail: Tail {
            hint: Some("Minutes between fetches of a feed"),
            ..Tail::DEFAULT
        },
    },
];

pub const WEATHER: &[Setting] = &[
    Setting {
        key: "weather.location",
        label: "Location",
        help: "where the weather is for, as [latitude, longitude] in degrees, north and east \
               positive; unset fetches nothing. Settings finds it from a place name",
        kind: Kind::Location(Field {
            get: |config| config.location,
            set: |config, location| config.location = location,
        }),
        tail: Tail {
            hint: Some("Latitude and longitude the weather is for"),
            example: Some("[52.52, 13.41]"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "weather.place",
        label: "Place name",
        help: "the location's name, which the Weather Surface shows",
        kind: Kind::Text(Field {
            get: |config| config.place.clone(),
            set: |config, place| config.place = place,
        }),
        tail: Tail {
            hint: Some("Name the Weather Surface shows"),
            example: Some("\"Berlin\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "weather.units",
        label: "Units",
        help: "°C and km/h, or °F and mph",
        kind: Kind::Choice(
            Choices::labeled(
                &["metric", "imperial"],
                &[
                    ("metric", "\u{00b0}C \u{00b7} km/h"),
                    ("imperial", "\u{00b0}F \u{00b7} mph"),
                ],
            ),
            Field {
                get: |config| match config.units {
                    Units::Metric => "metric",
                    Units::Imperial => "imperial",
                },
                set: |config, units| {
                    config.units = match units {
                        "imperial" => Units::Imperial,
                        _ => Units::Metric,
                    };
                },
            },
        ),
        tail: Tail {
            hint: Some("Metric or imperial"),
            ..Tail::DEFAULT
        },
    },
];

pub const MEDIA: &[Setting] = &[
    Setting {
        key: "media.artwork_shape",
        label: "Artwork shape",
        help: "Album artwork in the full media player",
        kind: Kind::Choice(
            Choices::labeled(
                &["theme", "square", "rounded", "circle"],
                &[("theme", "Theme default")],
            ),
            Field {
                get: |config| config.artwork_shape,
                set: |config, name| config.artwork_shape = name,
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "media.visualizer",
        label: "Media visualizer",
        help: "what moves beside a playing track",
        kind: Kind::Choice(
            Choices::named(Visualizer::NAMES),
            Field {
                get: |config| config.visualizer.name(),
                set: |config, name| config.visualizer = Visualizer::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What moves beside a playing track"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "media.lyrics",
        label: "Synced lyrics",
        help: "the current line of a playing track's synced lyrics on the Media Surface, from a .lrc file beside a local track, or also from LRCLIB, which is told the track's title, artist, album and length",
        kind: Kind::Choice(
            Choices::named(LyricsSource::NAMES),
            Field {
                get: |config| config.lyrics.name(),
                set: |config, name| config.lyrics = LyricsSource::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Show the current lyric line; lrclib asks the internet"),
            ..Tail::DEFAULT
        },
    },
];

pub const UI: &[Setting] = &[Setting {
    key: "ui.describe",
    label: "UI tree",
    help: "what `kanade ui describe` says of the windows, and so what an agent or script can read: \"structure\" is roles, names, states and places with every label and value `<redacted>`; \"content\" adds what notifications, the clipboard, the calendar and lyrics show (never a password), for debugging on this machine; \"off\" refuses `kanade ui` entirely",
    kind: Kind::Choice(
        Choices::named(UiDescribe::NAMES),
        Field {
            get: |config| config.ui_describe.name(),
            set: |config, name| config.ui_describe = UiDescribe::named(name),
        },
    ),
    tail: Tail {
        hint: Some("What the UI tree says; content shows notification and clipboard text"),
        ..Tail::DEFAULT
    },
}];

pub const LAUNCHER: &[Setting] = &[
    Setting {
        key: "launcher.actions",
        label: "App actions",
        help: "an app's own actions, like a browser's New Private Window, are rows of the Launcher once two letters are typed",
        kind: Kind::Switch(Field {
            get: |config| config.launcher_actions,
            set: |config, on| config.launcher_actions = on,
        }),
        tail: Tail {
            hint: Some("List an app's own actions in the Launcher"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "launcher.commands",
        label: "Commands",
        help: "Kanade's own commands, like Toggle Caffeine or Screenshot Area, are rows of the Launcher once two letters of their name are typed; pressing one runs it",
        kind: Kind::Switch(Field {
            get: |config| config.launcher_commands,
            set: |config, on| config.launcher_commands = on,
        }),
        tail: Tail {
            hint: Some("List Kanade's own commands in the Launcher"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "launcher.style",
        label: "Where it opens",
        help: "\"island\" opens the Launcher in the Island's own body; \"detached\" opens it in a window of its own, centred on the focused output",
        kind: Kind::Choice(
            Choices::labeled(
                LauncherStyle::NAMES,
                &[("island", "In the Island"), ("detached", "Centred window")],
            ),
            Field {
                get: |config| config.launcher_style.name(),
                set: |config, name| config.launcher_style = LauncherStyle::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Open the Launcher in the Island or on its own"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "launcher.quicklinks",
        label: "Quicklinks",
        help: "your own rows in the Launcher, each a title and a target: a url opened in the default browser, or an argv list run directly with no shell, a leading `~/` in a word being your home directory; `passes_query = true` adds the typed query as one last word and hides the row until something is typed, and a row that fits nothing does not hide the web's rows; a layer replaces the list below; file only",
        kind: Kind::Quicklinks(Field {
            get: |config| config.quicklinks.clone(),
            set: |config, links| config.quicklinks = links,
        }),
        tail: Tail {
            hint: None,
            example: Some(
                "[{ title = \"GitHub\", url = \"https://github.com\" }, { title = \"Notes\", argv = [\"kitty\", \"-e\", \"vim\", \"~/notes.md\"] }, { title = \"Look up\", argv = [\"lookup\"], passes_query = true }]",
            ),
            ..Tail::DEFAULT
        },
    },
];

pub const SETTINGS: &[Setting] = &[Setting {
    key: "settings.health_notice",
    label: "Health notice",
    help: "tell once, at the first start with checks that need attention, to open Settings' Health page",
    kind: Kind::Switch(Field {
        get: |config| config.health_notice,
        set: |config, on| config.health_notice = on,
    }),
    tail: Tail {
        hint: Some("Tell once when checks need attention"),
        ..Tail::DEFAULT
    },
}];

pub const SCREEN_LIMIT: Range = Range {
    least: 0,
    most: 24 * 60,
};

pub const SCREEN_TIME: &[Setting] = &[
    Setting {
        key: "screen-time.limit",
        label: "Daily limit",
        help: "minutes of focused time before one notice that day, 0 for none",
        kind: Kind::Minutes(
            SCREEN_LIMIT,
            Field {
                get: |config| config.screen_time_limit,
                set: |config, limit| config.screen_time_limit = limit,
            },
        ),
        tail: Tail {
            hint: Some("Minutes before one notice; 0 for none"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "screen-time.titles",
        label: "Remember titles",
        help: "keep the focused window's title in the private screen-time file, off so only the app id is kept",
        kind: Kind::Switch(Field {
            get: |config| config.screen_time_titles,
            set: |config, on| config.screen_time_titles = on,
        }),
        tail: Tail {
            hint: Some("Keep window titles in the private file"),
            ..Tail::DEFAULT
        },
    },
];

pub const LIVE_STALE: Range = Range {
    least: 1,
    most: 1440,
};

pub const LIVE: &[Setting] = &[Setting {
    key: "live.stale",
    label: "Withdraw after",
    help: "how long a live Activity from `kanade activity` shows without a word from its program",
    kind: Kind::Minutes(
        LIVE_STALE,
        Field {
            get: |config| config.live_stale,
            set: |config, stale| config.live_stale = stale,
        },
    ),
    tail: Tail {
        hint: Some("How long to keep a live Activity its program stopped updating"),
        ..Tail::DEFAULT
    },
}];
