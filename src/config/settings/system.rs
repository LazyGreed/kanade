use super::super::*;

pub const BATTERY: &[Setting] = &[
    Setting {
        key: "battery.low",
        label: "Low battery",
        help: "at or below, a draining battery shows on the island",
        kind: Kind::Percent(
            Battery::LOW,
            Field {
                get: |config| config.battery.low,
                set: |config, low| config.battery.low = low,
            },
        ),
        tail: Tail {
            hint: Some("Show the battery on the Island at or below this"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "battery.critical",
        label: "Critical battery",
        help: "at or below, the battery interrupts and battery.critical_action counts down; one above battery.low counts as battery.low",
        kind: Kind::Percent(
            Battery::CRITICAL,
            Field {
                get: |config| config.battery.critical,
                set: |config, critical| config.battery.critical = critical,
            },
        ),
        tail: Tail {
            hint: Some("Count down to the critical action at or below this"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "battery.critical_action",
        label: "When critical",
        help: "what a draining critical battery does after a 60 s countdown that Cancel or a charger stops: \"none\", \"suspend\", \"hibernate\" or \"poweroff\"",
        kind: Kind::Choice(
            Choices::labeled(
                CriticalAction::NAMES,
                &[
                    ("none", "Nothing"),
                    ("suspend", "Sleep"),
                    ("hibernate", "Hibernate"),
                    ("poweroff", "Power off"),
                ],
            ),
            Field {
                get: |config| config.battery.critical_action.name(),
                set: |config, name| config.battery.critical_action = CriticalAction::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What a critical battery does after a 60 s countdown"),
            ..Tail::DEFAULT
        },
    },
];

pub const BRIGHTNESS: &[Setting] = &[Setting {
    key: "brightness.backend",
    label: "Brightness backend",
    help: "what sets the brightness: \"backlight\", an external monitor over \"ddcci\" (DDC/CI, needs the i2c-dev module and access to /dev/i2c-*), or \"auto\" for the backlight, else a monitor",
    kind: Kind::Choice(
        Choices::labeled(
            Backend::NAMES,
            &[
                ("auto", "Automatic"),
                ("backlight", "Backlight"),
                ("ddcci", "Monitor (DDC/CI)"),
            ],
        ),
        Field {
            get: |config| config.brightness_backend.name(),
            set: |config, name| config.brightness_backend = Backend::named(name),
        },
    ),
    tail: Tail {
        hint: Some("Backlight or an external monitor over DDC/CI"),
        restart: true,
        ..Tail::DEFAULT
    },
}];

pub const CAPTURE: &[Setting] = &[
    Setting {
        key: "capture.annotate",
        label: "Annotate screenshots",
        help: "a screenshot `capture screenshot` saved opens in an editor on the focused output, to draw rectangles and arrows and save a copy beside it; off, only the saved notice shows. The pointer draws; Escape closes without writing and Ctrl+Z takes back the last shape",
        kind: Kind::Switch(Field {
            get: |config| config.capture_annotate,
            set: |config, on| config.capture_annotate = on,
        }),
        tail: Tail {
            hint: Some("Open a saved screenshot in the annotation editor"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "recording.quality",
        label: "Recording quality",
        help: "how much of the picture a screen recording keeps: \"low\", \"medium\", \"high\" or \"max\". Each is one fixed quantizer for the encoder in use, so a still screen costs nothing and a busy one what it needs; each step changes the size of a busy picture by about a quarter",
        kind: Kind::Choice(
            Choices::labeled(
                Quality::NAMES,
                &[
                    ("low", "Low"),
                    ("medium", "Medium"),
                    ("high", "High"),
                    ("max", "Max"),
                ],
            ),
            Field {
                get: |config| config.recording.quality.name(),
                set: |config, name| config.recording.quality = Quality::named(name),
            },
        ),
        tail: Tail {
            hint: Some("How much of the picture a recording keeps"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "recording.encoder",
        label: "Recording encoder",
        help: "what encodes a screen recording as H.264: \"vaapi\" (the GPU through VA-API: Intel, AMD), \"nvenc\" (an NVIDIA GPU), \"software\" (libx264 on the CPU), or \"auto\" for the first that works, in that order; NVENC is not tried while VA-API works, so an NVIDIA GPU that sleeps stays asleep. One that does not work gives way to software, which `kanade doctor` and the log say. Read when a recording starts",
        kind: Kind::Choice(
            Choices::labeled(
                Preference::NAMES,
                &[
                    ("auto", "Automatic"),
                    ("vaapi", "VA-API (Intel, AMD)"),
                    ("nvenc", "NVENC (NVIDIA)"),
                    ("software", "Software (CPU)"),
                ],
            ),
            Field {
                get: |config| config.recording.encoder.name(),
                set: |config, name| config.recording.encoder = Preference::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What encodes a recording"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "recording.device",
        label: "Recording render node",
        help: "the DRM render node VA-API encodes on, like /dev/dri/renderD128; unset finds an Intel or AMD one, the GPU that drives the display first, and never an NVIDIA one",
        kind: Kind::Node(Field {
            get: |config| config.recording.device.clone(),
            set: |config, device| config.recording.device = device,
        }),
        tail: Tail {
            hint: Some("Render node for VA-API; unset finds one"),
            example: Some("\"/dev/dri/renderD128\""),
            ..Tail::DEFAULT
        },
    },
];

pub const DICTATE: &[Setting] = &[
    Setting {
        key: "dictate.insert",
        label: "Insert dictation",
        help: "where a dictation's text goes: \"copy\" puts it on the clipboard, \"paste\" puts it there and sends Ctrl+V to the focused window, \"type\" types it with wtype. Either of the last two falls back to the clipboard, marked sensitive, when the window in front is not the one you started in, is in dictate.never_in, or wtype fails",
        kind: Kind::Choice(
            Choices::labeled(
                Insertion::NAMES,
                &[("copy", "Copy"), ("paste", "Paste"), ("type", "Type")],
            ),
            Field {
                get: |config| config.dictate.insert.name(),
                set: |config, name| config.dictate.insert = Insertion::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What to do with the text"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dictate.never_in",
        label: "Never insert into",
        help: "app ids, as niri names them (`niri msg windows`), whose windows only ever get the clipboard, like a password manager",
        kind: Kind::Words(Field {
            get: |config| config.dictate.never_in.clone(),
            set: |config, apps| config.dictate.never_in = apps,
        }),
        tail: Tail {
            hint: None,
            example: Some("[\"org.keepassxc.KeePassXC\"]"),
            ..Tail::DEFAULT
        },
    },
];

pub const NIGHT_LIGHT: &[Setting] = &[
    Setting {
        key: "night-light.mode",
        label: "Night light",
        help: "warms the screen through wlsunset: \"off\", \"on\" all day, or on a \"schedule\" from sunset to sunrise",
        kind: Kind::Choice(
            Choices::labeled(
                NightMode::NAMES,
                &[("off", "Off"), ("on", "Always"), ("schedule", "Schedule")],
            ),
            Field {
                get: |config| config.night_light.mode.name(),
                set: |config, name| config.night_light.mode = NightMode::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Warm the screen at night"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "night-light.temperature",
        label: "Warmth",
        help: "the screen's color temperature while warm; lower is warmer, 6500 is neutral",
        kind: Kind::Kelvin(
            NightLight::TEMPERATURE,
            Field {
                get: |config| config.night_light.temperature,
                set: |config, kelvin| config.night_light.temperature = kelvin,
            },
        ),
        tail: Tail {
            hint: Some("Lower is warmer; 6500 is neutral"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "night-light.sunset",
        label: "Warm from",
        help: "when the schedule warms the screen, as \"HH:MM\"; with night-light.sunrise it is the schedule, else the sun at weather.location is",
        kind: Kind::DayTime(Field {
            get: |config| config.night_light.sunset,
            set: |config, time| config.night_light.sunset = time,
        }),
        tail: Tail {
            hint: Some("When the screen turns warm"),
            example: Some("\"20:00\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "night-light.sunrise",
        label: "Neutral from",
        help: "when the schedule turns the screen neutral again, as \"HH:MM\"",
        kind: Kind::DayTime(Field {
            get: |config| config.night_light.sunrise,
            set: |config, time| config.night_light.sunrise = time,
        }),
        tail: Tail {
            hint: Some("When the screen turns neutral again"),
            example: Some("\"07:00\""),
            ..Tail::DEFAULT
        },
    },
];

// the names as `"a", "b"`, for what a key expects
pub(in crate::config) fn quoted(names: &[&str]) -> String {
    names
        .iter()
        .map(|name| format!("{name:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

// what `focus.auto` takes
pub(in crate::config) const FOCUS_AUTO: &[&str] = &["cast"];

pub const FOCUS: &[Setting] = &[
    Setting {
        key: "focus.dnd",
        label: "Do Not Disturb",
        help: "Focus turns Do Not Disturb on, and off again if it was off before",
        kind: Kind::Switch(Field {
            get: |config| config.focus.dnd,
            set: |config, on| config.focus.dnd = on,
        }),
        tail: Tail {
            hint: Some("Focus quiets the Banners"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "focus.caffeine",
        label: "Caffeine",
        help: "Focus keeps the session awake, and releases it again if it was not held before",
        kind: Kind::Switch(Field {
            get: |config| config.focus.caffeine,
            set: |config, on| config.focus.caffeine = on,
        }),
        tail: Tail {
            hint: Some("Focus keeps the session awake"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "focus.night_light",
        label: "Night light",
        help: "Focus warms the screen, and turns the night light off again if it was off before",
        kind: Kind::Switch(Field {
            get: |config| config.focus.night_light,
            set: |config, on| config.focus.night_light = on,
        }),
        tail: Tail {
            hint: Some("Focus warms the screen"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "focus.auto",
        label: "Automatic Focus",
        help: "what turns Focus on by itself, and off again when it ends, only if nobody turned Focus on or off meanwhile: \"cast\" is a screen cast running (needs the privacy Module); empty is never",
        kind: Kind::Names(
            FOCUS_AUTO,
            Field {
                get: |config| {
                    if config.focus.cast {
                        vec!["cast"]
                    } else {
                        Vec::new()
                    }
                },
                set: |config, names| config.focus.cast = names.contains(&"cast"),
            },
        ),
        tail: Tail {
            hint: None,
            example: Some("[\"cast\"]"),
            ..Tail::DEFAULT
        },
    },
];

pub const CONTROLS: &[Setting] = &[Setting {
    key: "controls.tiles",
    label: "Controls tiles",
    help: "the switches the Controls Surface shows, in order, each \"name\" or \"name:size\" (wifi, bluetooth, caffeine, dnd, night-light, focus, charge-limit, power-profile, media, capture; half, full or icon, where wifi and bluetooth have no icon); at most three rows, a tile this machine cannot use, like the charge limit without a battery that has one, is left out; the pencil in Controls edits them",
    kind: Kind::Tiles(Field {
        get: |config| config.tiles.clone(),
        set: |config, tiles| config.tiles = tiles,
    }),
    tail: Tail {
        hint: Some("Their order and size; add one, like focus or wifi:full, then Enter"),
        ..Tail::DEFAULT
    },
}];
