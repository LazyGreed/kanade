use super::super::*;

// the longest `lock.grace`, so a lock the idle Module asked for is never open for long
pub const LOCK_GRACE: Range = Range { least: 0, most: 30 };

pub const LOCK: &[Setting] = &[
    Setting {
        key: "lock.backdrop",
        label: "Backdrop",
        help: "what the lock screen shows behind the clock: the wallpaper awww shows on that output \"blurred\", sharp as \"wallpaper\", \"dimmed\", or \"solid\"; solid also stands in for a wallpaper that is not png, jpeg, webp, gif or svg",
        kind: Kind::Choice(
            Choices::named(LockBackdrop::NAMES),
            Field {
                get: |config| config.lock_backdrop.name(),
                set: |config, name| config.lock_backdrop = LockBackdrop::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What shows behind the lock screen clock"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.placement",
        label: "Placement",
        help: "Position the lock screen content horizontally",
        kind: Kind::Choice(
            Choices::named(&["auto", "left", "center", "right"]),
            Field {
                get: |c| c.lock_placement,
                set: |c, v| c.lock_placement = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.clock_layout",
        label: "Clock layout",
        help: "Arrange the time on the lock screen",
        kind: Kind::Choice(
            Choices::named(&["classic", "stacked", "compact"]),
            Field {
                get: |c| c.lock_clock_layout,
                set: |c, v| c.lock_clock_layout = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.widgets",
        label: "Lock screen widgets",
        help: "Show battery status, weather or both while locked",
        kind: Kind::Choice(
            Choices::named(&["none", "battery", "weather", "both"]),
            Field {
                get: |c| c.lock_widgets,
                set: |c, v| c.lock_widgets = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.clock_size",
        label: "Clock size",
        help: "size of the time on the lock screen in logical pixels",
        kind: Kind::Pixels(
            Range {
                least: 64,
                most: 112,
            },
            Field {
                get: |config| config.lock_clock_size,
                set: |config, size| config.lock_clock_size = size,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.avatar",
        label: "Avatar",
        help: "show the account picture or initial above the lock screen password field",
        kind: Kind::Switch(Field {
            get: |config| config.lock_avatar,
            set: |config, on| config.lock_avatar = on,
        }),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.depth",
        label: "Clock depth",
        help: "layer the clock with the lock screen background",
        kind: Kind::Switch(Field {
            get: |config| config.lock_depth,
            set: |config, on| config.lock_depth = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "lock.animated",
        label: "Animated background",
        help: "allow motion in the lock screen background",
        kind: Kind::Switch(Field {
            get: |config| config.lock_animated,
            set: |config, on| config.lock_animated = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "lock.spectrum",
        label: "Audio spectrum",
        help: "show an audio spectrum on the lock screen",
        kind: Kind::Switch(Field {
            get: |config| config.lock_spectrum,
            set: |config, on| config.lock_spectrum = on,
        }),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "lock.media",
        label: "Media player",
        help: "what anyone can see and use while locked: \"controls\" for playback buttons, \"details\" to also show title, artist, artwork and progress with seeking, or \"off\" to hide the player",
        kind: Kind::Choice(
            Choices::named(LockMedia::NAMES),
            Field {
                get: |config| config.lock_media.name(),
                set: |config, name| config.lock_media = LockMedia::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Details shows titles, artists and artwork to anyone while locked"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.pam_service",
        label: "PAM service",
        help: "the PAM service that checks the password, a file of that name in /etc/pam.d; unset uses login. Letters, digits, dots, dashes and underscores. Only the first hidden prompt gets the password; an echoed or later one fails the check, and PAM's own messages show under the field. A name with no file refuses every lock",
        kind: Kind::PamService(Field {
            get: |config| config.lock_pam.clone(),
            set: |config, service| config.lock_pam = service,
        }),
        tail: Tail {
            hint: Some("PAM service that checks the lock screen password"),
            example: Some("\"login\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "lock.grace",
        label: "Grace",
        help: "seconds after the idle Module locks the session in which any key, click, scroll or pointer movement unlocks it without a password; never for `kanade lock`, a lock before sleep or a lock asked again after a failure; 0 is none",
        kind: Kind::Seconds(
            LOCK_GRACE,
            Field {
                get: |config| config.lock_grace,
                set: |config, seconds| config.lock_grace = seconds,
            },
        ),
        tail: Tail {
            hint: Some("Seconds after an idle lock when input unlocks without a password; 0 none"),
            ..Tail::DEFAULT
        },
    },
];

pub const SDDM_BLUR: Range = Range {
    least: 0,
    most: 128,
};
pub const SDDM_DIM: Range = Range {
    least: 0,
    most: 100,
};

// the login screen's look (`kanade sddm`); nothing here touches the system, which only `kanade sddm
// status` says how to do, with root
pub const SDDM: &[Setting] = &[
    Setting {
        key: "sddm.theme",
        label: "Theme",
        help: "the SDDM theme `kanade sddm` writes its look for, by its directory name; unset is Kanade's own, kanade",
        kind: Kind::Text(Field {
            get: |config| config.sddm_theme.clone(),
            set: |config, theme| config.sddm_theme = theme,
        }),
        tail: Tail {
            hint: Some("SDDM theme the login screen's look is written for"),
            example: Some("\"kanade\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.background",
        label: "Background",
        help: "what the login screen shows behind the clock: the wallpaper awww shows when `kanade sddm sync` runs, the image at sddm.background_path, the solid color sddm.surface, or \"none\", which writes no picture",
        kind: Kind::Choice(
            Choices::named(SddmBackground::NAMES),
            Field {
                get: |config| config.sddm_background.name(),
                set: |config, name| config.sddm_background = SddmBackground::named(name),
            },
        ),
        tail: Tail {
            hint: Some("What shows behind the login screen clock"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.background_path",
        label: "Background image",
        help: "the image for sddm.background \"path\": png, jpeg, webp, gif or svg, a symbolic link to one is followed; its first frame",
        kind: Kind::Path(Field {
            get: |config| config.sddm_background_path.clone(),
            set: |config, path| config.sddm_background_path = path,
        }),
        tail: Tail {
            hint: Some("Image for the login screen when its background is a path"),
            example: Some("\"~/Pictures/login.png\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.surface",
        label: "Surface color",
        help: "the login screen's color where there is no picture, #rrggbb; unset is the theme's own",
        kind: Kind::Text(Field {
            get: |config| config.sddm_surface.clone(),
            set: |config, surface| config.sddm_surface = surface,
        }),
        tail: Tail {
            hint: Some("Login screen color where there is no picture"),
            example: Some("\"#0c0d11\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.blur",
        label: "Blur",
        help: "how far the login screen's picture is blurred, in pixels of the picture; 32 is the lock screen's, 0 is sharp",
        kind: Kind::Pixels(
            SDDM_BLUR,
            Field {
                get: |config| config.sddm_blur,
                set: |config, blur| config.sddm_blur = blur,
            },
        ),
        tail: Tail {
            hint: Some("Blur of the login screen's picture; 0 sharp"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.dim",
        label: "Dim",
        help: "how dark the login screen's picture is made, whole percent of black over it; 0 is none",
        kind: Kind::Percent(
            SDDM_DIM,
            Field {
                get: |config| config.sddm_dim,
                set: |config, dim| config.sddm_dim = dim,
            },
        ),
        tail: Tail {
            hint: Some("Black shade over the login screen's picture, percent"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "sddm.sync",
        label: "Keep in sync",
        help: "whether the shell writes the login screen's picture again whenever the wallpaper changes, with sddm.background \"wallpaper\", once root has made the overlay directory (`kanade sddm status` prints the command); off by default, as the file is readable by the login screen's own user and by anyone who can read the overlay directory, so it holds a picture of your desktop",
        kind: Kind::Switch(Field {
            get: |config| config.sddm_sync,
            set: |config, on| config.sddm_sync = on,
        }),
        tail: Tail {
            hint: Some("Write the login screen's picture whenever the wallpaper changes"),
            ..Tail::DEFAULT
        },
    },
];

// whole seconds each idle stage waits, up to a day, 0 being never
pub const IDLE_SECONDS: Range = Range {
    least: 0,
    most: 86_400,
};

pub(in crate::config) fn stage(after: Option<Duration>) -> u32 {
    after.map_or(0, |after| {
        u32::try_from(after.as_secs()).unwrap_or(u32::MAX)
    })
}

pub(in crate::config) fn after(seconds: u32) -> Option<Duration> {
    (seconds > 0).then(|| Duration::from_secs(u64::from(seconds)))
}

// what the idle Module does, and when
pub const IDLE: &[Setting] = &[
    Setting {
        key: "idle.dim",
        label: "Dim after",
        help: "seconds idle before the screens fade toward dark, until the lock; any input brings them back; 0 is never",
        kind: Kind::Seconds(
            IDLE_SECONDS,
            Field {
                get: |config| stage(config.idle.dim),
                set: |config, seconds| config.idle.dim = after(seconds),
            },
        ),
        tail: Tail {
            hint: Some("Idle time before the screens fade toward dark; 0 never"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "idle.lock",
        label: "Lock after",
        help: "seconds idle before the session locks, as `kanade lock` does; 0 is never",
        kind: Kind::Seconds(
            IDLE_SECONDS,
            Field {
                get: |config| stage(config.idle.lock),
                set: |config, seconds| config.idle.lock = after(seconds),
            },
        ),
        tail: Tail {
            hint: Some("Idle time before the session locks; 0 never"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "idle.screen_off",
        label: "Screens off after",
        help: "seconds idle before niri powers the monitors off, back on at any input; never before the lock holds; 0 is never",
        kind: Kind::Seconds(
            IDLE_SECONDS,
            Field {
                get: |config| stage(config.idle.screen_off),
                set: |config, seconds| config.idle.screen_off = after(seconds),
            },
        ),
        tail: Tail {
            hint: Some("Idle time before the monitors switch off; 0 never"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "idle.suspend",
        label: "Suspend after",
        help: "seconds idle before the machine suspends, through logind; never before the lock holds; 0 is never",
        kind: Kind::Seconds(
            IDLE_SECONDS,
            Field {
                get: |config| stage(config.idle.suspend),
                set: |config, seconds| config.idle.suspend = after(seconds),
            },
        ),
        tail: Tail {
            hint: Some("Idle time before the machine suspends; 0 never"),
            ..Tail::DEFAULT
        },
    },
];
