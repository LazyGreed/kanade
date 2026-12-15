use super::super::*;

pub const NOTIFICATIONS: &[Setting] = &[
    Setting {
        key: "notifications.sound",
        label: "Notification sounds",
        help: "a notification arriving plays the sound it names, else a default, through pw-play or canberra-gtk-play; never under Do Not Disturb",
        kind: Kind::Switch(Field {
            get: |config| config.notification_sound,
            set: |config, on| config.notification_sound = on,
        }),
        tail: Tail {
            hint: Some("Play a sound for each notification"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.fullscreen_silence",
        label: "Silence in fullscreen",
        help: "while a fullscreen window covers the focused output, a non-Critical Banner waits and no notification sound plays; a Critical one, and one a rule lets bypass Do Not Disturb, still shows; waiting Banners show when it no longer covers, without the sound again",
        kind: Kind::Switch(Field {
            get: |config| config.notification_fullscreen_silence,
            set: |config, on| config.notification_fullscreen_silence = on,
        }),
        tail: Tail {
            hint: Some("Hold quiet Banners while a fullscreen window covers the focused output"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_file",
        label: "Default sound",
        help: "the sound of a notification whose sender and urgency name none: an absolute file path (a leading ~/ is your home) or a freedesktop sound name; unset plays message-new-instant, and a missing file is noted and replaced by it",
        kind: Kind::Path(Field {
            get: |config| config.notification_sounds.file.clone(),
            set: |config, file| config.notification_sounds.file = file,
        }),
        tail: Tail {
            hint: Some("Sound file or name; empty for the default"),
            example: Some("\"~/Music/ding.oga\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_volume",
        label: "Sound volume",
        help: "the volume of a notification sound, for that sound alone and never the system volume; 0 plays none, and a rule's volume goes over it",
        kind: Kind::Percent(
            SOUND_VOLUME,
            Field {
                get: |config| config.notification_sounds.volume,
                set: |config, volume| config.notification_sounds.volume = volume,
            },
        ),
        tail: Tail {
            hint: Some("Volume of notification sounds"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_low",
        label: "Low urgency sound",
        help: "the sound of a Low notification whose sender names none: a file, a freedesktop sound name or \"off\"; unset follows sound_file",
        kind: Kind::Path(Field {
            get: |config| config.notification_sounds.low.clone(),
            set: |config, sound| config.notification_sounds.low = sound,
        }),
        tail: Tail {
            hint: None,
            example: Some("\"off\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_normal",
        label: "Normal urgency sound",
        help: "the sound of a Normal notification whose sender names none: a file, a freedesktop sound name or \"off\"; unset follows sound_file",
        kind: Kind::Path(Field {
            get: |config| config.notification_sounds.normal.clone(),
            set: |config, sound| config.notification_sounds.normal = sound,
        }),
        tail: Tail {
            hint: None,
            example: Some("\"message-new-instant\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.sound_critical",
        label: "Critical urgency sound",
        help: "the sound of a Critical notification whose sender names none: a file, a freedesktop sound name or \"off\"; unset follows sound_file; never under Do Not Disturb",
        kind: Kind::Path(Field {
            get: |config| config.notification_sounds.critical.clone(),
            set: |config, sound| config.notification_sounds.critical = sound,
        }),
        tail: Tail {
            hint: None,
            example: Some("\"~/Music/alarm.oga\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "notifications.rules",
        label: "Notification rules",
        help: "per app: the first rule whose app, desktop_entry, category and summary piece all match, ignoring case, sets banner, history, sound (false, a file or a sound name), volume (%), bypass_dnd, timeout (ms) and urgency",
        kind: Kind::Rules(Field {
            get: |config| config.notification_rules.clone(),
            set: |config, rules| config.notification_rules = rules,
        }),
        tail: Tail {
            hint: None,
            example: Some(
                "[{ app = \"Slack\", banner = false }, { summary = \"battery\", bypass_dnd = true }]",
            ),
            ..Tail::DEFAULT
        },
    },
];

pub const OSD: &[Setting] = &[Setting {
    key: "osd.layout",
    label: "Keyboard layout switch",
    help: "a keyboard layout switch shows as an OSD, with two or more layouts",
    kind: Kind::Switch(Field {
        get: |config| config.osd_layout,
        set: |config, on| config.osd_layout = on,
    }),
    tail: Tail {
        hint: Some("Show a keyboard layout switch"),
        ..Tail::DEFAULT
    },
}];

pub const WINDOWS: &[Setting] = &[Setting {
    key: "windows.apps",
    label: "App matching",
    help: "app id = the .desktop file it belongs to, where Kanade's guess is wrong",
    kind: Kind::AppIds(Field {
        get: |config| config.apps.clone(),
        set: |config, apps| config.apps = apps,
    }),
    tail: Tail {
        hint: Some("Name the .desktop file of an app Kanade mismatches"),
        example: Some("{ jetbrains-idea = \"intellij-idea-ultimate-edition\" }"),
        ..Tail::DEFAULT
    },
}];

pub const GESTURES: &[Setting] = &[Setting {
    key: "gestures",
    label: "Gestures",
    help: "gesture name = the Kanade verb it runs, like \"island collapse\"; record a gesture with `kanade gesture record <name>`; never a program, which a hook or a verb of yours runs; file only",
    kind: Kind::Gestures(Field {
        get: |config| config.gestures.clone(),
        set: |config, gestures| config.gestures = gestures,
    }),
    tail: Tail {
        hint: None,
        example: Some("{ circle = \"launcher open\", check = \"island collapse\" }"),
        ..Tail::DEFAULT
    },
}];

pub const DOCK: &[Setting] = &[
    Setting {
        key: "dock.pinned",
        label: "Pinned apps",
        help: ".desktop file ids, in the Dock's order",
        kind: Kind::DesktopIds(Field {
            get: |config| config.pinned.clone(),
            set: |config, pinned| config.pinned = pinned,
        }),
        tail: Tail {
            hint: None,
            example: Some("[\"firefox\", \"kitty\"]"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.edge",
        label: "Edge",
        help: "the edge of the screen the Dock sits on; beside the Island, on its edge and side or either centered, it sits further in than the Island; wherever the Island grows over it, as an open Surface, it steps aside and fades back as the Island closes",
        kind: Kind::Choice(
            Choices::named(Edge::NAMES),
            Field {
                get: |config| config.dock_place.anchor.edge.name(),
                set: |config, name| config.dock_place.anchor.edge = Edge::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Which screen edge the Dock sits on"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.align",
        label: "Side",
        help: "where along its edge the Dock sits",
        kind: Kind::Choice(
            Choices::named(Along::NAMES),
            Field {
                get: |config| config.dock_place.anchor.along.name(),
                set: |config, name| config.dock_place.anchor.along = Along::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Where along its edge the Dock sits"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.autohide",
        label: "Hide until needed",
        help: "the Dock hides until the pointer touches the edge under it; beside the Island it always shows, as the pointer could not reach past the Island; merged with it, it folds into the Island as `merge = \"fold\"` does",
        kind: Kind::Switch(Field {
            get: |config| config.dock_place.autohide,
            set: |config, on| config.dock_place.autohide = on,
        }),
        tail: Tail {
            hint: Some("Hide until the pointer touches the edge"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.reserve",
        label: "Keep windows clear",
        help: "windows keep off the Dock's strip of the screen, unless it autohides; off, it floats over them",
        kind: Kind::Switch(Field {
            get: |config| config.dock_place.reserve,
            set: |config, on| config.dock_place.reserve = on,
        }),
        tail: Tail {
            hint: Some("Keep windows out from under the Dock"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.magnification",
        label: "Magnification",
        help: "how much an icon grows under the pointer, its neighbors less",
        kind: Kind::Choice(
            Choices::named(Magnify::NAMES),
            Field {
                get: |config| config.magnify.name(),
                set: |config, name| config.magnify = Magnify::named(name),
            },
        ),
        tail: Tail {
            hint: Some("How much an icon grows under the pointer"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.size",
        label: "Icon size",
        help: "how big the icons are at rest; the gaps between and how far the swell under the pointer reaches grow with them",
        kind: Kind::Choice(
            Choices::named(DockSize::NAMES),
            Field {
                get: |config| config.dock_size.name(),
                set: |config, name| config.dock_size = DockSize::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Icon size at rest"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "dock.merge",
        label: "Join the Island",
        help: "how the Dock and the Island join where they share an edge and a side, along a top or bottom edge: crown, the Island rising from the Dock's middle; keystone, the Island the Dock's middle piece; fold, the Dock unfolding out of the Island under the pointer; off, the Dock beside the Island, further in",
        kind: Kind::Choice(
            Choices::named(Merge::NAMES),
            Field {
                get: |config| config.merge.name(),
                set: |config, name| config.merge = Merge::named(name),
            },
        ),
        tail: Tail {
            hint: Some("How the Dock joins the Island on a shared edge"),
            ..Tail::DEFAULT
        },
    },
];

pub const WALLPAPER: &[Setting] = &[
    Setting {
        key: "wallpaper.directory",
        label: "Wallpaper folder",
        help: "the images the Wallpapers Surface shows, else ~/Pictures/Wallpapers; an empty folder is filled once from the Favorites list at https://github.com/ItsTerm1n4l/Wallpapers",
        kind: Kind::Path(Field {
            get: |config| config.wallpapers.clone(),
            set: |config, wallpapers| config.wallpapers = wallpapers,
        }),
        tail: Tail {
            hint: Some("Images the Wallpapers Surface shows"),
            example: Some("\"~/Pictures/Wallpapers\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.density",
        label: "Wallpaper gallery density",
        help: "Thumbnail size in the wallpaper picker",
        kind: Kind::Choice(
            Choices::named(&["compact", "balanced", "large"]),
            Field {
                get: |config| config.wallpaper_density,
                set: |config, name| config.wallpaper_density = name,
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "wallpaper.collections",
        label: "Wallpaper collections",
        help: "Local TOML file listing wallpaper collections",
        kind: Kind::Path(Field {
            get: |c| c.wallpaper_collections.clone(),
            set: |c, v| c.wallpaper_collections = v,
        }),
        tail: Tail {
            example: Some("\"~/Pictures/collections.toml\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.per_monitor",
        label: "Wallpaper per monitor",
        help: "on, a wallpaper picked in the shell (the Wallpapers Surface, `kanade wallpaper shuffle`) is set on that monitor alone; off, on every monitor. `kanade wallpaper set --output` names one either way",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_per_monitor,
            set: |config, on| config.wallpaper_per_monitor = on,
        }),
        tail: Tail {
            hint: Some("Pick a wallpaper for each monitor, or one for all"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.transition",
        label: "Transition",
        help: "contagion, outline, ripple, liquid, ink, pixelate, burn and depth animate in Kanade. For awww transitions, \"simple\" fades at its own pace, \"fade\" fades, \"wipe\" sweeps across, \"grow\" opens a circle and \"outer\" closes one, from the tile chosen on the Wallpapers Surface, else the middle, and \"random\" lets awww pick one each time",
        kind: Kind::Choice(
            Choices::named(Transition::KINDS),
            Field {
                get: |config| config.transition.kind,
                set: |config, kind| config.transition.kind = kind,
            },
        ),
        tail: Tail {
            hint: Some("How the wallpaper changes to a new image"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.moving",
        label: "Moving wallpapers",
        help: "on, a moving image or video picked as the wallpaper is drawn by Kanade, at the speed it was made at, and pauses while the session is locked, the compositor's overview is open or a fullscreen or maximized window covers its monitor; off, awww shows such a file as its first picture",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_moving,
            set: |config, on| config.wallpaper_moving = on,
        }),
        tail: Tail {
            hint: Some("Play animated GIFs, APNGs and local videos"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "wallpaper.parallax",
        label: "Wallpaper parallax",
        help: "shift the wallpaper to give the desktop a sense of depth",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_parallax,
            set: |config, on| config.wallpaper_parallax = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "wallpaper.gradient",
        label: "Wallpaper gradient",
        help: "shade the wallpaper with a color gradient",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_gradient,
            set: |config, on| config.wallpaper_gradient = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "wallpaper.glow",
        label: "Wallpaper glow",
        help: "add a soft glow to the wallpaper",
        kind: Kind::Switch(Field {
            get: |config| config.wallpaper_glow,
            set: |config, on| config.wallpaper_glow = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "wallpaper.transition_duration",
        label: "Transition length",
        help: "how long a transition other than \"simple\" takes",
        kind: Kind::Millis(Field {
            get: |config| config.transition.duration,
            set: |config, duration| config.transition.duration = duration,
        }),
        tail: Tail {
            hint: Some("How long a transition takes"),
            ..Tail::DEFAULT
        },
    },
];
