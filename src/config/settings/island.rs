use super::super::*;

pub const ISLAND: &[Setting] = &[
    Setting {
        key: "reduced_motion",
        label: "Reduce motion",
        help: "the island snaps to its new shape and fades its content; the fade is 80 ms at 100% animation speed; KANADE_REDUCED_MOTION=1 or 0 overrides it",
        kind: Kind::Switch(Field {
            get: |config| config.island.motion == Mode::Reduced,
            set: |config, reduced| {
                config.island.motion = if reduced { Mode::Reduced } else { Mode::Spring };
            },
        }),
        tail: Tail {
            hint: Some("Snap to new shapes instead of morphing"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "clock",
        label: "Clock format",
        help: "the time an idle island shows: \"24h\" (14:05) or \"12h\" (2:05 PM)",
        kind: Kind::Choice(
            Choices::labeled(&["24h", "12h"], &[("24h", "14:05"), ("12h", "2:05 PM")]),
            Field {
                get: |config| match config.clock {
                    Hours::TwentyFour => "24h",
                    Hours::Twelve => "12h",
                },
                set: |config, hours| {
                    config.clock = match hours {
                        "12h" => Hours::Twelve,
                        _ => Hours::TwentyFour,
                    };
                },
            },
        ),
        tail: Tail {
            hint: Some("How an idle Island writes the time"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.hover",
        label: "Peek delay",
        help: "pointer resting on a Compact island before it peeks",
        kind: Kind::Millis(Field {
            get: |config| config.island.hover,
            set: |config, hover| config.island.hover = hover,
        }),
        tail: Tail {
            hint: Some("How long the pointer rests before a Peek"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.expand",
        label: "Expansion",
        help: "morph to a larger form",
        kind: Kind::Millis(Field {
            get: |config| config.island.expand,
            set: |config, expand| config.island.expand = expand,
        }),
        tail: Tail {
            hint: Some("How long growing to a larger form takes"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.surface_change",
        label: "Content change",
        help: "one Surface replacing another, and a new track dissolving in",
        kind: Kind::Millis(Field {
            get: |config| config.island.surface_change,
            set: |config, change| config.island.surface_change = change,
        }),
        tail: Tail {
            hint: Some("How long one Surface takes to replace another"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.collapse",
        label: "Collapse",
        help: "morph to a smaller form",
        kind: Kind::Millis(Field {
            get: |config| config.island.collapse,
            set: |config, collapse| config.island.collapse = collapse,
        }),
        tail: Tail {
            hint: Some("How long shrinking to a smaller form takes"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "timings.grace",
        label: "Leave delay",
        help: "pointer out before a Peek or Surface collapses",
        kind: Kind::Millis(Field {
            get: |config| config.island.grace,
            set: |config, grace| config.island.grace = grace,
        }),
        tail: Tail {
            hint: Some("How long the Island waits after the pointer leaves"),
            ..Tail::DEFAULT
        },
    },
    // the island's, since `workspace` reads it as well as `osd`
    Setting {
        key: "timings.osd",
        label: "Feedback duration",
        help: "the OSD, and a workspace switch on the island",
        kind: Kind::Millis(Field {
            get: |config| config.osd,
            set: |config, osd| config.osd = osd,
        }),
        tail: Tail {
            hint: Some("How long volume, brightness and workspace changes show"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "theme.palette",
        label: "Legacy palette image",
        help: "accepted from older config files; no longer changes the shell theme",
        kind: Kind::Path(Field {
            get: |config| config.palette.clone(),
            set: |config, palette| config.palette = palette,
        }),
        tail: Tail {
            hint: None,
            example: Some("\"~/Pictures/wallpaper.jpg\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "shell.mode",
        label: "Arrangement",
        help: "separate keeps the Island and Dock in their own positions; combined puts both in one shell, with apps on either side",
        kind: Kind::Choice(
            Choices::named(ShellMode::NAMES),
            Field {
                get: |config| config.shell.mode.name(),
                set: |config, name| config.shell.mode = ShellMode::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Keep the Island and Dock apart, or join them in one shell"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "shell.edge",
        label: "Combined edge",
        help: "which top or bottom edge the combined shell hangs from; stored while Separate is active",
        kind: Kind::Choice(
            Choices::named(&["top", "bottom"]),
            Field {
                get: |config| config.shell.anchor.edge.name(),
                set: |config, name| config.shell.anchor.edge = Edge::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Top or bottom edge the joined shell hangs from"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "shell.align",
        label: "Combined position",
        help: "where along that edge the combined shell sits; stored while Separate is active",
        kind: Kind::Choice(
            Choices::named(Along::NAMES),
            Field {
                get: |config| config.shell.anchor.along.name(),
                set: |config, name| config.shell.anchor.along = Along::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Where along that edge the joined shell sits"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "shell.interaction_volume",
        label: "Interaction volume",
        help: "volume for opening, closing and switching controls. Set to 0 to mute. Do Not Disturb also silences these sounds.",
        kind: Kind::Percent(
            SOUND_VOLUME,
            Field {
                get: |config| config.shell.interaction_volume,
                set: |config, volume| config.shell.interaction_volume = volume,
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.tone",
        label: "Color tone",
        help: "selects light or dark for Settings and all three finishes",
        kind: Kind::Choice(
            Choices::named(Tone::NAMES),
            Field {
                get: |config| config.appearance.tone.name(),
                set: |config, name| config.appearance.tone = Tone::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Light or dark for Settings, apps and all finishes"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.finish",
        label: "Finish",
        help: "\"mono\" uses wallpaper neutrals or gray with the selected accent. \"paper\" uses warm paper or charcoal with cobalt accents, independent of wallpaper and artwork. \"blur\" uses a wallpaper tint over compositor blur on niri 26.04 with ext_background_effect or Umbriel with the blur-kanade layer rule. Elsewhere the tint stays opaque",
        kind: Kind::Choice(
            Choices::named(Finish::NAMES),
            Field {
                get: |config| config.appearance.finish.name(),
                set: |config, name| config.appearance.finish = Finish::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Material for the Custom profile"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.glass_tint",
        label: "Glass tint",
        help: "Adjusts frosted glass density when Finish is Blur: \"clear\" shows more backdrop, \"default\" balances contrast and translucency, and \"tinted\" deepens legibility.",
        kind: Kind::Choice(
            Choices::named(GlassTint::NAMES),
            Field {
                get: |config| config.appearance.glass_tint.name(),
                set: |config, name| config.appearance.glass_tint = GlassTint::named(name),
            },
        ),
        tail: Tail {
            hint: Some("Glass density for Blur finish"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.tone_mode",
        label: "Automatic tone",
        help: "Manual uses Color tone. Schedule follows local switch times. Sun uses weather.location and falls back to Schedule without a location or daily sunrise and sunset.",
        kind: Kind::Choice(
            Choices::named(ToneMode::NAMES),
            Field {
                get: |c| c.appearance.tone_mode.name(),
                set: |c, v| c.appearance.tone_mode = ToneMode::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.light_at",
        label: "Light at",
        help: "Local time for light mode, 07:00 if empty",
        kind: Kind::DayTime(Field {
            get: |c| c.appearance.light_at,
            set: |c, v| c.appearance.light_at = v,
        }),
        tail: Tail {
            example: Some("\"07:00\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.dark_at",
        label: "Dark at",
        help: "Local time for dark mode, 19:00 if empty",
        kind: Kind::DayTime(Field {
            get: |c| c.appearance.dark_at,
            set: |c, v| c.appearance.dark_at = v,
        }),
        tail: Tail {
            example: Some("\"19:00\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.profile",
        label: "Profile",
        help: "Studio uses balanced Mono, Notebook uses square Paper and Glass uses rounded Blur with wallpaper accents. Custom restores your finish, shape and accent.",
        kind: Kind::Choice(
            Choices::named(Profile::NAMES),
            Field {
                get: |c| c.appearance.profile.name(),
                set: |c, v| c.appearance.profile = Profile::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.profile_mode",
        label: "Automatic profile",
        help: "Manual uses Profile. Schedule uses Light at and Dark at. Sun follows the weather location and falls back to those times.",
        kind: Kind::Choice(
            Choices::named(ToneMode::NAMES),
            Field {
                get: |c| c.appearance.profile_mode.name(),
                set: |c, v| c.appearance.profile_mode = ToneMode::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.day_profile",
        label: "Day profile",
        help: "Profile from the light time or sunrise until night",
        kind: Kind::Choice(
            Choices::named(Profile::NAMES),
            Field {
                get: |c| c.appearance.day_profile.name(),
                set: |c, v| c.appearance.day_profile = Profile::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.night_profile",
        label: "Night profile",
        help: "Profile from the dark time or sunset until day",
        kind: Kind::Choice(
            Choices::named(Profile::NAMES),
            Field {
                get: |c| c.appearance.night_profile.name(),
                set: |c, v| c.appearance.night_profile = Profile::named(v),
            },
        ),
        tail: Tail::DEFAULT,
    },
    Setting {
        key: "appearance.shape",
        label: "Corners",
        help: "In Custom, follow the finish or choose rounded, balanced or square corners",
        kind: Kind::Choice(
            Choices::named(Corners::NAMES),
            Field {
                get: |c| c.appearance.shape.name(),
                set: |c, v| c.appearance.shape = Corners::named(v),
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.opacity",
        label: "Opacity",
        help: "Surface opacity in percent",
        kind: Kind::Percent(
            Range {
                least: 50,
                most: 100,
            },
            Field {
                get: |c| c.appearance.opacity,
                set: |c, v| c.appearance.opacity = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.spacing",
        label: "Spacing",
        help: "Spacing between items as a percentage of the default",
        kind: Kind::Percent(
            Range {
                least: 80,
                most: 120,
            },
            Field {
                get: |c| c.appearance.spacing,
                set: |c, v| c.appearance.spacing = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.radius",
        label: "Corner radius",
        help: "Use 0 to follow the corner style or set a radius in pixels",
        kind: Kind::Pixels(
            Range { least: 0, most: 48 },
            Field {
                get: |c| c.appearance.radius,
                set: |c, v| c.appearance.radius = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.blur_enabled",
        label: "Background blur",
        help: "Allow background blur on supported compositors",
        kind: Kind::Switch(Field {
            get: |c| c.appearance.blur_enabled,
            set: |c, v| c.appearance.blur_enabled = v,
        }),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.accent",
        label: "Accent",
        help: "In Custom, use the finish, wallpaper or a custom color adjusted for contrast",
        kind: Kind::Choice(
            Choices::named(Accent::NAMES),
            Field {
                get: |c| c.appearance.accent.name(),
                set: |c, v| c.appearance.accent = Accent::named(v),
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.custom_accent",
        label: "Custom color",
        help: "Enter #RRGGBB for the Custom accent. Leave empty to use the finish",
        kind: Kind::Text(Field {
            get: |c| c.appearance.custom_accent.clone(),
            set: |c, v| c.appearance.custom_accent = v,
        }),
        tail: Tail {
            example: Some("\"#485BFF\""),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.surface",
        label: "Surface color",
        help: "Enter #RRGGBB or leave empty to follow the finish",
        kind: Kind::Text(Field {
            get: |c| c.appearance.surface.clone(),
            set: |c, v| c.appearance.surface = v,
        }),
        tail: Tail {
            example: Some("\"#20242A\""),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.foreground",
        label: "Text color",
        help: "Enter #RRGGBB or leave empty for automatic text color",
        kind: Kind::Text(Field {
            get: |c| c.appearance.foreground.clone(),
            set: |c, v| c.appearance.foreground = v,
        }),
        tail: Tail {
            example: Some("\"#F5F5F6\""),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.gradient_end",
        label: "Gradient end color",
        help: "Enter #RRGGBB to blend from the surface color or leave empty for a solid surface",
        kind: Kind::Text(Field {
            get: |c| c.appearance.gradient_end.clone(),
            set: |c, v| c.appearance.gradient_end = v,
        }),
        tail: Tail {
            example: Some("\"#38405A\""),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.gradient_angle",
        label: "Gradient angle",
        help: "Set the gradient direction in degrees",
        kind: Kind::Count(
            Count {
                range: Range {
                    least: 0,
                    most: 359,
                },
                unit: "°",
                expected: "whole degrees",
            },
            Field {
                get: |c| c.appearance.gradient_angle,
                set: |c, v| c.appearance.gradient_angle = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.noise",
        label: "Noise",
        help: "Adjust the amount of grain on surfaces",
        kind: Kind::Percent(
            Range {
                least: 0,
                most: 100,
            },
            Field {
                get: |c| c.appearance.noise,
                set: |c, v| c.appearance.noise = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.ambient",
        label: "Ambient light",
        help: "Adjust the strength of ambient lighting",
        kind: Kind::Percent(
            Range {
                least: 0,
                most: 100,
            },
            Field {
                get: |c| c.appearance.ambient,
                set: |c, v| c.appearance.ambient = v,
            },
        ),
        tail: Tail {
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.app_overrides",
        label: "App tone overrides",
        help: "Set kitty, foot, luciole, browser, niri, umbriel or obs to dark, light, inherit or off (e.g. kitty=dark,foot=off). Leave empty to clear overrides.",
        kind: Kind::Text(Field {
            get: |c| {
                (!c.appearance.app_overrides.is_empty()).then(|| c.appearance.app_overrides.clone())
            },
            set: |c, v| c.appearance.app_overrides = v.unwrap_or_default(),
        }),
        tail: Tail {
            example: Some("\"kitty=dark,foot=light\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.sync",
        label: "Sync desktop appearance",
        help: "shares the global tone, finish, accent and supported corner shapes with GTK, Qt, KDE, niri, Umbriel, Kitty, Foot, Luciole, OBS Studio and browser chrome. Restart GTK, Qt and OBS apps after changes",
        kind: Kind::Switch(Field {
            get: |config| config.appearance.sync,
            set: |config, sync| config.appearance.sync = sync,
        }),
        tail: Tail {
            hint: Some("Match supported apps to the global appearance"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.accessibility",
        label: "Follow desktop accessibility",
        help: "follow the desktop's reduced motion and higher contrast preferences (the settings portal): the first turns reduced_motion on, the second makes the Island, Dock and Banners a solid finish, with nothing written to your files; reduced_motion = true or KANADE_REDUCED_MOTION=1 win over a desktop that does not ask, KANADE_REDUCED_MOTION=0 over one that does; the desktop is followed live while the shell runs, and turning this on or off applies at the next reload, which Settings makes, without a restart",
        kind: Kind::Switch(Field {
            get: |config| config.appearance.accessibility,
            set: |config, follow| config.appearance.accessibility = follow,
        }),
        tail: Tail {
            hint: Some("Reduce motion and raise contrast when the desktop asks"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "animation.damping",
        label: "Custom damping",
        help: "spring damping ratio for appearance.motion = \"custom\". Lower values bounce more. At 100% the spring settles without overshoot",
        kind: Kind::Percent(
            Range {
                least: 20,
                most: 100,
            },
            Field {
                get: |config| config.spring_damping,
                set: |config, percent| {
                    config.spring_damping = percent;
                    if config.custom_motion {
                        config.island.damping = percent as f32 / 100.0;
                    }
                },
            },
        ),
        tail: Tail {
            hint: Some(
                "Editing selects Custom. Lower values bounce more. At 100% there’s no overshoot",
            ),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "animation.speed",
        label: "Animation speed",
        help: "100% is unchanged; higher values are faster. Interaction delays and countdowns do not change",
        kind: Kind::Percent(
            ANIMATION_SPEED,
            Field {
                get: |config| config.animation_speed,
                set: |config, speed| config.animation_speed = speed,
            },
        ),
        tail: Tail {
            hint: Some("How fast the shell animates; 100% is the default"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.motion",
        label: "Spring character",
        help: "how the Island and Dock settle: \"bouncy\" like macOS, \"smooth\" with no overshoot, \"snappy\", \"playful\", or \"custom\" using animation.damping",
        kind: Kind::Choice(
            Choices::named(&["bouncy", "smooth", "snappy", "playful", "custom"]),
            Field {
                get: |config| {
                    if config.custom_motion {
                        "custom"
                    } else {
                        Bounce::of(config.island.damping).name()
                    }
                },
                set: |config, name| {
                    config.custom_motion = name == "custom";
                    config.island.damping = if config.custom_motion {
                        config.spring_damping as f32 / 100.0
                    } else {
                        Bounce::named(name).damping()
                    };
                },
            },
        ),
        tail: Tail {
            hint: Some("How the Island and Dock settle into place"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.font",
        label: "Font",
        help: "installed family for shell labels; unset uses Open Sauce One. A family without a static SemiBold face renders regular weights",
        kind: Kind::Text(Field {
            get: |config| config.appearance.font.clone(),
            set: |config, font| config.appearance.font = font,
        }),
        tail: Tail {
            hint: Some("Typeface for the shell's labels"),
            example: Some("\"Open Sauce One\""),
            // the runtime takes the font as the app starts
            restart: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.icon_theme",
        label: "Icon theme",
        help: "Installed icon theme to use when appearance sync is on",
        kind: Kind::Text(Field {
            get: |c| c.appearance.icon_theme.clone(),
            set: |c, v| c.appearance.icon_theme = v,
        }),
        tail: Tail {
            example: Some("\"Papirus\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.cursor_theme",
        label: "Cursor theme",
        help: "Installed cursor theme to use when appearance sync is on",
        kind: Kind::Text(Field {
            get: |c| c.appearance.cursor_theme.clone(),
            set: |c, v| c.appearance.cursor_theme = v,
        }),
        tail: Tail {
            example: Some("\"Adwaita\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "appearance.scale",
        label: "Interface size",
        help: "the size of everything Kanade draws, on top of each output's own scale: 100% is unchanged, 125% a quarter larger. Windows already open keep their size; the lock screen is not scaled",
        kind: Kind::Percent(
            UI_SCALE,
            Field {
                get: |config| config.appearance.scale,
                set: |config, scale| config.appearance.scale = scale,
            },
        ),
        tail: Tail {
            hint: Some("Make the whole shell smaller or larger; 100% is the default"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.edge",
        label: "Edge",
        help: "the edge of the screen the Island hangs from",
        kind: Kind::Choice(
            Choices::named(Edge::NAMES),
            Field {
                get: |config| config.island_place.anchor.edge.name(),
                set: |config, name| config.island_place.anchor.edge = Edge::named(name),
            },
        ),
        tail: Tail {
            hint: None,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.align",
        label: "Side",
        help: "where along its edge the Island sits",
        kind: Kind::Choice(
            Choices::named(Along::NAMES),
            Field {
                get: |config| config.island_place.anchor.along.name(),
                set: |config, name| config.island_place.anchor.along = Along::named(name),
            },
        ),
        tail: Tail {
            hint: None,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.layout",
        label: "Island layout",
        help: "Choose automatic, compact or expanded layout for the Island",
        kind: Kind::Choice(
            Choices::labeled(
                &["auto", "compact", "expanded", "media", "timers"],
                &[("media", "Expand media"), ("timers", "Expand timers")],
            ),
            Field {
                get: |c| c.island_layout,
                set: |c, v| c.island_layout = v,
            },
        ),
        tail: Tail {
            hint: Some("Expand media or timers when they lead. Other activities use Auto."),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.priorities",
        label: "Activity priority",
        help: "Persistent activities in priority order (timer, recording, dictation, battery, reminder, caffeine, live, media). An empty list uses automatic priority.",
        kind: Kind::Words(Field {
            get: |c| c.island_priorities.clone(),
            set: |c, v| c.island_priorities = v,
        }),
        tail: Tail {
            hint: Some(
                "Drag an activity or use Up and Down. The first takes priority. Alerts still interrupt.",
            ),
            example: Some("[\"media\", \"timer\"]"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.width",
        label: "Largest width",
        help: "how wide the Surfaces with a list grow, as their content asks",
        kind: Kind::Pixels(
            Largest::WIDTH,
            Field {
                get: |config| config.largest.width,
                set: |config, px| config.largest.width = px,
            },
        ),
        tail: Tail {
            hint: Some("How wide a list Surface can grow"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.height",
        label: "Largest height",
        help: "how tall the Surfaces with a list grow, as their content asks",
        kind: Kind::Pixels(
            Largest::HEIGHT,
            Field {
                get: |config| config.largest.height,
                set: |config, px| config.largest.height = px,
            },
        ),
        tail: Tail {
            hint: Some("How tall a list Surface can grow"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.autohide",
        label: "Hide at Rest",
        help: "an idle Island slides past its edge, back as the pointer touches the edge under it or anything shows",
        kind: Kind::Switch(Field {
            get: |config| config.island_place.autohide,
            set: |config, on| config.island_place.autohide = on,
        }),
        tail: Tail {
            hint: Some("Slide away while idle, back at the screen edge"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.reserve",
        label: "Keep windows clear",
        help: "windows keep off the Island's strip of the screen, unless it autohides; off, it floats over them",
        kind: Kind::Switch(Field {
            get: |config| config.island_place.reserve,
            set: |config, on| config.island_place.reserve = on,
        }),
        tail: Tail {
            hint: Some("Keep windows out from under the Island"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.wheel",
        label: "Wheel sets the volume",
        help: "the wheel over the Island sets the volume while it shows Media or the volume; over anything else it does nothing",
        kind: Kind::Switch(Field {
            get: |config| config.island_wheel,
            set: |config, on| config.island_wheel = on,
        }),
        tail: Tail {
            hint: Some("Scroll over the Island to set the volume"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "island.device_events",
        label: "Device events",
        help: "a Bluetooth device connecting or going, the charger plugged in or out, a new sound output and a Wi-Fi network joined show on the Island for a moment, each while its Module is on",
        kind: Kind::Switch(Field {
            get: |config| config.device_events,
            set: |config, on| config.device_events = on,
        }),
        tail: Tail {
            hint: Some("Show a device connecting or a charger plugged in"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "bar.on",
        label: "Bar",
        help: "draw the Island's small forms as a bar along its edge: the time and date leading, the battery and capture dots trailing, instead of a pill around its content; along a left or right edge it stays upright",
        kind: Kind::Switch(Field {
            get: |config| config.bar.on,
            set: |config, on| config.bar.on = on,
        }),
        tail: Tail {
            hint: Some("Draw the Island as a bar along its edge"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "bar.width",
        label: "Bar length",
        help: "how much of the output's width the bar spans",
        kind: Kind::Percent(
            Bar::WIDTH,
            Field {
                get: |config| config.bar.width,
                set: |config, width| config.bar.width = width,
            },
        ),
        tail: Tail {
            hint: Some("How far across the screen the bar reaches"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.clock",
        label: "Clock at Rest",
        help: "an idle Island shows the time; with it and the battery off, the Island hides as it does with autohide",
        kind: Kind::Switch(Field {
            get: |config| config.rest.clock,
            set: |config, on| config.rest.clock = on,
        }),
        tail: Tail {
            hint: Some("Show the time while idle"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.battery",
        label: "Battery at Rest",
        help: "an idle Island shows the battery's percent after the time",
        kind: Kind::Switch(Field {
            get: |config| config.rest.battery,
            set: |config, on| config.rest.battery = on,
        }),
        tail: Tail {
            hint: Some("Show the battery after the time"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.peek.battery",
        label: "Battery in the clock's Peek",
        help: "the time's Peek shows the battery's percent beside the time, where an autohidden Island is seen",
        kind: Kind::Switch(Field {
            get: |config| config.rest.peek_battery,
            set: |config, on| config.rest.peek_battery = on,
        }),
        tail: Tail {
            hint: Some("Show the battery in the time's Peek"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.peek.weather",
        label: "Weather in the clock's Peek",
        help: "the time's Peek shows the weather beside the date",
        kind: Kind::Switch(Field {
            get: |config| config.rest.weather,
            set: |config, on| config.rest.weather = on,
        }),
        tail: Tail {
            hint: Some("Show the weather beside the date"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "rest.peek.agenda",
        label: "Agenda in the clock's Peek",
        help: "the time's Peek shows the next event beside the date",
        kind: Kind::Switch(Field {
            get: |config| config.rest.agenda,
            set: |config, on| config.rest.agenda = on,
        }),
        tail: Tail {
            hint: Some("Show the next event beside the date"),
            per_output: true,
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "privacy.indicators",
        label: "Capture indicators",
        help: "dots at the Island's trailing end while a microphone, camera or screen cast is in use, and the apps named in Controls, with whether a cast captures a window or a screen; not shown over a fullscreen window",
        kind: Kind::Switch(Field {
            get: |config| config.privacy_indicators,
            set: |config, on| config.privacy_indicators = on,
        }),
        tail: Tail {
            hint: Some("Mark a microphone, camera or screen cast in use"),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "clipboard.exclude",
        label: "Exclude from clipboard history",
        help: "Skip text containing any of these comma-separated phrases, ignoring case",
        kind: Kind::Text(Field {
            get: |c| c.clipboard_exclude.clone(),
            set: |c, v| c.clipboard_exclude = v,
        }),
        tail: Tail {
            example: Some("\"private, confidential\""),
            ..Tail::DEFAULT
        },
    },
    Setting {
        key: "banners.entrance",
        label: "Banner entrance",
        help: "how a Banner comes in: \"morph\" out from under the Island, \"drop\" from the edge, or \"fade\"",
        kind: Kind::Choice(
            Choices::named(Entrance::NAMES),
            Field {
                get: |config| config.entrance.name(),
                set: |config, name| config.entrance = Entrance::named(name),
            },
        ),
        tail: Tail {
            hint: Some("How a Banner arrives"),
            ..Tail::DEFAULT
        },
    },
    // the island's, since it cannot be turned off
    Setting {
        key: "modules",
        label: "Modules",
        help: "every Module is on unless set to false here; idle, dictation and screen-time are off unless set to true",
        kind: Kind::Modules(Field {
            get: |config| config.off.clone(),
            set: |config, off| config.off = off,
        }),
        tail: Tail {
            hint: None,
            // the runtime registers windows only at start
            restart: true,
            ..Tail::DEFAULT
        },
    },
];

#[test]
fn activity_layouts_round_trip() {
    let layout = ISLAND.iter().find(|s| s.key == "island.layout").unwrap();
    for name in ["media", "timers"] {
        let mut config = Config::default();
        let text = format!("island.layout = '{name}'");
        let (problems, _) = layer(&mut config, &text, MIGRATIONS, None);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(layout.kind.value(&config), Some(Value::String(name.into())));
    }
}
