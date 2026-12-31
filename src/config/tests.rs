use super::*;

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

// each text a file over the last, as `load` applies them; the problems by file
fn layers(texts: &[&str], migrations: &[Migration]) -> (Config, Vec<Vec<(usize, String)>>) {
    let mut config = Config::default();
    let problems = texts
        .iter()
        .map(|text| layer(&mut config, text, migrations, Some("/home/you")).0)
        .collect();

    (config, problems)
}

fn one(text: &str) -> (Config, Vec<(usize, String)>) {
    let (config, mut problems) = layers(&[text], MIGRATIONS);

    (config, problems.remove(0))
}

fn said(list: &[(usize, &str)]) -> Vec<(usize, String)> {
    list.iter()
        .map(|&(line, what)| (line, what.to_owned()))
        .collect()
}

#[test]
fn interaction_volume_defaults_to_mute_and_accepts_whole_percentages() {
    assert_eq!(Config::default().shell.interaction_volume, 0);
    for volume in [0, 25, 100] {
        let (config, problems) = one(&format!("[shell]\ninteraction_volume = {volume}"));
        assert!(problems.is_empty());
        assert_eq!(config.shell.interaction_volume, volume);
    }
    for invalid in ["-1", "101", "0.5"] {
        let (_, problems) = one(&format!("shell.interaction_volume = {invalid}"));
        assert!(!problems.is_empty());
    }
}

#[test]
fn island_priorities_and_output_layouts_layer_independently() {
    let (config, problems) = layers(
        &[
            "island.priorities = ['media', 'timer']\nisland.layout = 'compact'\n[output.'DP-1'.island]\nlayout = 'media'",
            "island.priorities = ['timer', 'timer']\noutput.DP-1.island.layout = 'invalid'",
            "island.priorities = ['unknown']",
        ],
        MIGRATIONS,
    );
    assert_eq!(problems.iter().map(Vec::len).collect::<Vec<_>>(), [0, 2, 1]);
    assert_eq!(config.island_priorities, ["media", "timer"]);
    assert_eq!(config.on("DP-1").island_layout, "media");
    assert_eq!(config.on("DP-2").island_layout, "compact");
}

#[test]
fn surface_choices_round_trip_and_reject_unknown_values() {
    for (key, default, choices) in [
        (
            "wallpaper.density",
            "balanced",
            &["compact", "balanced", "large"][..],
        ),
        ("calendar.week_start", "monday", &["monday", "sunday"]),
        (
            "media.artwork_shape",
            "theme",
            &["theme", "square", "rounded", "circle"],
        ),
    ] {
        let kind = &setting(key).unwrap().kind;
        assert_eq!(kind.value(&Config::default()), Some(Value::from(default)));
        for choice in choices {
            let value = Value::from(*choice);
            let (cfg, problems) = layers(
                &[&format!("{key} = {value}"), &format!("{key} = 'invalid'")],
                MIGRATIONS,
            );
            assert!(problems[0].is_empty(), "{problems:?}");
            assert_eq!(problems[1].len(), 1);
            assert_eq!(kind.value(&cfg), Some(value));
        }
    }
}

#[test]
fn desktop_effects_are_opt_in() {
    let effects = |cfg: &Config| {
        [
            cfg.wallpaper_parallax,
            cfg.wallpaper_gradient,
            cfg.wallpaper_glow,
            cfg.lock_depth,
            cfg.lock_animated,
            cfg.lock_spectrum,
        ]
    };
    assert_eq!(effects(&Config::default()), [false; 6]);
    let (cfg, problems) = one(
        "wallpaper.parallax = true\nwallpaper.gradient = true\nwallpaper.glow = true\nlock.depth = true\nlock.animated = true\nlock.spectrum = true",
    );
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(effects(&cfg), [true; 6]);
}

#[test]
fn desk_resources_and_plugin_editing_are_opt_in_per_output() {
    let (cfg, problems) = one("[output.external.desk]\nresources = true\nedit = true");
    assert!(problems.is_empty(), "{problems:?}");
    let external = cfg.on("external");
    assert!(external.desk_resources && external.desk_edit);
    let other = cfg.on("other");
    assert!(!other.desk_resources && !other.desk_edit);
    for face in ["resources", "plugin-1", "plugin-2", "plugin-3"] {
        let (cfg, problems) = one(&format!("desk.place.{face} = {{ x = 1, y = 2 }}"));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(cfg.desk_place.get(face), Some(&Spot::new(1, 2)));
    }
}

#[test]
fn desk_geometry_round_trips_per_output() {
    let spot = Spot {
        x: 72,
        y: 92,
        size: Some((520, 130)),
    };
    let (cfg, problems) = one(&format!(
        "desk.place.clock = {{ x = 60, y = 80 }}\noutput.external.desk.place.clock = {}",
        spot.value()
    ));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(cfg.on("external").desk_place["clock"], spot);
    assert_eq!(cfg.on("other").desk_place["clock"], Spot::new(60, 80));
    for dims in [
        "width = 1",
        "height = 2",
        "width = 0, height = 2",
        "width = 22, height = 1.5",
    ] {
        let (_, problems) = one(&format!("desk.place.clock = {{ x = 1, y = 2, {dims} }}"));
        assert_eq!(problems.len(), 1);
    }
}

#[test]
fn profiles_can_switch_without_changing_tone_or_losing_custom_values() {
    let (mut cfg, problems) = one(r#"
        weather.location = [0, 0]
        [appearance]
        profile_mode = "sun"
        day_profile = "glass"
        night_profile = "custom"
        shape = "square"
        finish = "paper"
        accent = "custom"
        opacity = 76
        [output.external.appearance]
        tone = "light"
        finish = "mono"
        opacity = 91
    "#);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(cfg.appearance.automatic());
    assert!(cfg.refresh_tone(43_200));
    assert_eq!(cfg.appearance.tone, Tone::Dark);
    assert_eq!(cfg.appearance.finish, Finish::Blur);
    assert!(!cfg.refresh_tone(43_260));
    assert!(cfg.refresh_tone(86_400));
    assert_eq!(cfg.appearance.tone, Tone::Dark);
    assert_eq!(cfg.appearance.finish, Finish::Paper);
    assert_eq!(cfg.appearance.shape, Corners::Square);
    assert_eq!(cfg.appearance.accent, Accent::Custom);
    assert_eq!(cfg.appearance.opacity, 76);
    assert!(cfg.refresh_tone(129_600));
    let external = cfg.on("external");
    assert_eq!(external.appearance.tone, Tone::Light);
    assert_eq!(external.appearance.finish, Finish::Mono);
    assert_eq!(external.appearance.opacity, 91);
    cfg.appearance.profile_mode = ToneMode::Manual;
    assert!(cfg.refresh_tone(129_600));
    assert_eq!(cfg.appearance.profile, Profile::Custom);
    assert_eq!(cfg.appearance.finish, Finish::Paper);
}

#[test]
fn invalid_clipboard_exclusion_list_at_startup_applies_no_phrases() {
    let (cfg, problems) = one(r#"
        clipboard.exclude = "private, ,secret"
        appearance.opacity = 75
    "#);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].0, 2);
    assert_eq!(cfg.clipboard_exclude, None);
    assert_eq!(cfg.appearance.opacity, 75);
}

#[test]
fn custom_finish_lock_and_data_settings_validate_before_replacing_a_layer() {
    let (cfg, problems) = layers(
        &[
            r#"
        appearance.opacity = 50
        appearance.spacing = 120
        appearance.radius = 48
        appearance.blur_enabled = false
        appearance.icon_theme = "Papirus-Dark"
        appearance.cursor_theme = "Adwaita"
        clipboard.exclude = "Secret, .env"
        wallpaper.collections = "~/collections.toml"
        output.external.lock.clock_layout = "stacked"
        output.external.lock.widgets = "both"
    "#,
            r#"
        appearance.opacity = 49
        appearance.spacing = 121
        appearance.radius = 49
        appearance.blur_enabled = 0
        appearance.icon_theme = "../icons"
        appearance.cursor_theme = "bad/name"
        clipboard.exclude = "Secret,,token"
        wallpaper.collections = "https://example.org/file.toml"
        output.external.lock.clock_layout = "large"
        output.external.lock.widgets = "all"
    "#,
        ],
        MIGRATIONS,
    );
    assert!(problems[0].is_empty(), "{problems:?}");
    assert_eq!(problems[1].len(), 10, "{problems:?}");
    assert_eq!(cfg.appearance.opacity, 50);
    assert_eq!(cfg.appearance.spacing, 120);
    assert_eq!(cfg.appearance.radius, 48);
    assert!(!cfg.appearance.blur_enabled);
    assert_eq!(cfg.appearance.icon_theme.as_deref(), Some("Papirus-Dark"));
    assert_eq!(cfg.appearance.cursor_theme.as_deref(), Some("Adwaita"));
    assert_eq!(cfg.clipboard_exclude.as_deref(), Some("Secret, .env"));
    assert_eq!(
        cfg.wallpaper_collections.as_deref(),
        Some("/home/you/collections.toml")
    );
    assert_eq!(cfg.lock_clock_layout, "classic");
    assert_eq!(cfg.lock_widgets, "none");
    assert_eq!(cfg.on("external").lock_clock_layout, "stacked");
    assert_eq!(cfg.on("external").lock_widgets, "both");
    for kind in [
        "contagion",
        "outline",
        "ripple",
        "liquid",
        "ink",
        "pixelate",
        "burn",
        "depth",
    ] {
        let (cfg, problems) = one(&format!("wallpaper.transition = '{kind}'"));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(cfg.transition.kind, kind);
        assert!(cfg.transition.circle());
    }
}

#[test]
fn surface_effects_and_layout_preserve_defaults_and_valid_layers() {
    let defaults = Config::default();
    let a = &defaults.appearance;
    assert!(a.surface.is_none() && a.foreground.is_none() && a.gradient_end.is_none());
    assert_eq!((a.gradient_angle, a.noise, a.ambient), (0, 0, 0));
    assert!(a.app_overrides.is_empty());
    assert_eq!(
        (defaults.lock_placement, defaults.island_layout),
        ("auto", "auto")
    );

    let (cfg, problems) = layers(
        &[
            r#"
        appearance.surface = '#AbCdEf'
        appearance.foreground = '#fffFFF'
        appearance.gradient_end = '#112233'
        appearance.gradient_angle = 359
        appearance.noise = 100
        appearance.ambient = 45
        appearance.app_overrides = 'kitty=dark,foot=light'
        island.layout = 'expanded'
        lock.placement = 'center'
        output.external.lock.placement = 'left'
        output.external.appearance.noise = 0
        output.external.appearance.surface = '#000000'
        "#,
            r#"
        appearance.surface = '#bad'
        appearance.foreground = '#zzzzzz'
        appearance.gradient_end = 'red'
        appearance.gradient_angle = 360
        appearance.noise = -1
        appearance.ambient = 101
        appearance.app_overrides = 'kitty=dark,foot=blue'
        island.layout = 'large'
        lock.placement = 'top'
        "#,
        ],
        MIGRATIONS,
    );
    assert!(problems[0].is_empty(), "{problems:?}");
    assert_eq!(problems[1].len(), 9, "{problems:?}");
    let a = &cfg.appearance;
    assert_eq!(a.surface.as_deref(), Some("#AbCdEf"));
    assert_eq!(a.foreground.as_deref(), Some("#fffFFF"));
    assert_eq!(a.gradient_end.as_deref(), Some("#112233"));
    assert_eq!((a.gradient_angle, a.noise, a.ambient), (359, 100, 45));
    assert_eq!(a.app_overrides, "kitty=dark,foot=light");
    assert_eq!(
        (cfg.lock_placement, cfg.island_layout),
        ("center", "expanded")
    );
    let external = cfg.on("external");
    assert_eq!(external.lock_placement, "left");
    assert_eq!(external.appearance.noise, 0);
    assert_eq!(external.appearance.surface.as_deref(), Some("#000000"));
}

#[test]
fn app_tones_accept_sync_targets_and_clear_on_empty_string() {
    let overrides = "kitty=dark,foot=light,luciole=inherit,browser=off,niri=light,umbriel=off,obs=dark";
    let text = format!("appearance.app_overrides='{overrides}'");
    let (cfg, problems) = one(&text);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(cfg.appearance.app_overrides, overrides);

    let (cfg, problems) = layers(&[&text, "appearance.app_overrides=''"], MIGRATIONS);
    assert!(problems.iter().all(Vec::is_empty), "{problems:?}");
    assert!(cfg.appearance.app_overrides.is_empty());
}

#[test]
fn app_tones_reject_malformed_or_ambiguous_entries() {
    for invalid in [
        " ",
        "kitty",
        "unknown=dark",
        "kitty=auto",
        "kitty=inherit, kitty = off",
        "=dark",
        "kitty=dark,",
        "bad/name=dark",
        "kitty=light,kitty=dark",
    ] {
        let (cfg, problems) = one(&format!("appearance.app_overrides='{invalid}'"));
        assert_eq!(problems.len(), 1, "{invalid}");
        assert!(cfg.appearance.app_overrides.is_empty());
    }
}

#[test]
fn appearance_overrides_and_custom_colors_round_trip() {
    let (mut cfg, problems) = one(
        "[appearance]\nprofile='glass'\ntone_mode='sun'\nlight_at='07:15'\ndark_at='18:25'\n[output.DP-1.appearance]\nshape='square'\ntone='light'\naccent='custom'\ncustom_accent='#aAbBcC'\nfinish='paper'",
    );
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(cfg.appearance.tone_mode, ToneMode::Sun);
    assert_eq!(cfg.appearance.light_at.unwrap().to_string(), "07:15");
    assert_eq!(cfg.appearance.dark_at.unwrap().to_string(), "18:25");
    cfg.appearance.apply_profile();
    let screen = cfg.on("DP-1");
    assert_eq!(screen.appearance.tone, Tone::Light);
    assert_eq!(screen.appearance.finish, Finish::Paper);
    assert_eq!(screen.appearance.shape, Corners::Square);
    assert_eq!(screen.appearance.accent, Accent::Custom);
    assert_eq!(
        setting("appearance.custom_accent")
            .unwrap()
            .kind
            .value(&screen),
        Some(Value::from("#aAbBcC"))
    );
    assert_eq!(cfg.on("DP-2").appearance.shape, Corners::Rounded);
    assert_eq!(cfg.appearance.finish, Finish::Blur);
    for invalid in ["#abc", "#1122zz", "#112233ff", "#++1234", "white"] {
        let (cfg, problems) = layers(
            &[
                "appearance.custom_accent='#123456'",
                &format!("appearance.custom_accent='{invalid}'"),
            ],
            MIGRATIONS,
        );
        assert_eq!(problems[1].len(), 1);
        assert_eq!(cfg.appearance.custom_accent.as_deref(), Some("#123456"));
    }
}

// the node reaches `wf-recorder -d` and an `ffmpeg` device option: only a render node goes
#[test]
fn the_recording_device_is_a_render_node_or_nothing() {
    for device in ["/dev/dri/renderD128", "/dev/dri/renderD0"] {
        let (config, problems) = one(&format!("[recording]\ndevice = \"{device}\""));

        assert!(problems.is_empty(), "{device}: {problems:?}");
        assert_eq!(config.recording.device.as_deref(), Some(device));
    }

    let (config, problems) = one("[recording]\ndevice = \"\"");

    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(config.recording.device, None);

    for device in [
        "renderD128",
        "/dev/dri/card0",
        "/dev/dri/renderD",
        "/dev/dri/renderD12a",
        "/dev/dri/renderD128,x=y",
        "/dev/dri/../renderD128",
        "/dev/dri/renderD128\\n",
        "-v",
        " ",
    ] {
        let (config, problems) = one(&format!("[recording]\ndevice = \"{device}\""));

        assert_eq!(problems.len(), 1, "{device}: {problems:?}");
        assert!(problems[0].1.contains("render node"), "{problems:?}");
        assert_eq!(config.recording.device, None, "{device}");
    }

    // a number is no node either
    assert_eq!(one("[recording]\ndevice = 128").1.len(), 1);
}

#[test]
fn an_empty_file_is_the_defaults() {
    assert_eq!(one(""), (Config::default(), vec![]));
    assert_eq!(one("\n  # nothing\n"), (Config::default(), vec![]));
}

#[test]
fn old_finish_spelling_loads_and_writes_as_mono_in_either_layer() {
    let setting = setting("appearance.finish").unwrap();
    for version in [
        String::new(),
        format!("schema_version = {SCHEMA_VERSION}\n"),
    ] {
        let text = format!("{version}[appearance]\nfinish = \"tinted-solid\"");
        let (config, problems) = layers(&["appearance.finish = 'blur'", &text], MIGRATIONS);
        assert!(problems.iter().all(Vec::is_empty));
        assert_eq!(setting.kind.value(&config), Some(Value::from("mono")));
        let table = settings_table(&text).unwrap();
        assert_eq!(table["appearance"]["finish"].as_str(), Some("mono"));
    }
    assert_eq!(one("appearance.finish = 'tinted'").1.len(), 1);
}

#[test]
fn removed_finish_and_refraction_are_migrated() {
    for version in [None, Some(SCHEMA_VERSION - 1)] {
        let version = version.map_or(String::new(), |version| {
            format!("schema_version = {version}\n")
        });
        let text = format!(
            "{version}[appearance]\nfinish = \"liquid-glass\"\nrefraction = true\ntone = \"light\""
        );
        let (config, problems) = one(&text);

        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(config.appearance.finish, Finish::Mono);
        assert_eq!(config.appearance.tone, Tone::Light);
    }
}

#[test]
fn output_migration_uses_the_file_version_and_preserves_validation_lines() {
    let text = "schema_version = 5
appearance.finish = 'paper'
[output.'DP.1'.appearance]
finish = 'liquid-glass'
refraction = true";
    let (config, problems) = one(text);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(config.appearance.finish, Finish::Paper);
    assert_eq!(config.on("DP.1").appearance.finish, Finish::Mono);

    let (version, table) = versioned_table(text).unwrap();
    assert_eq!(version, 5);
    let appearance = &table["output"]["DP.1"]["appearance"];
    assert_eq!(appearance["finish"].as_str(), Some("mono"));
    assert!(appearance.get("refraction").is_none());

    let current = text.replace(
        "schema_version = 5",
        &format!("schema_version = {SCHEMA_VERSION}"),
    );
    let (config, problems) = one(&current);
    assert_eq!(config.on("DP.1").appearance.finish, Finish::Paper);
    assert_eq!(problems.iter().map(|p| p.0).collect::<Vec<_>>(), [4, 5]);
    let alias = current.replace("liquid-glass", "tinted-solid");
    let table = settings_table(&alias).unwrap();
    assert_eq!(
        table["output"]["DP.1"]["appearance"]["finish"].as_str(),
        Some("mono")
    );
}

#[test]
fn custom_spring_is_order_independent_and_preserves_preset_timing() {
    for text in [
        "appearance.motion = 'custom'\nanimation.damping = 86",
        "animation.damping = 86\nappearance.motion = 'custom'",
    ] {
        let (config, problems) = one(text);
        assert!(problems.is_empty(), "{problems:?}");
        let timings = config.animation_timings();
        assert_eq!(timings.damping, 0.86);
        assert_eq!(timings.expand, Timings::default().expand);
        assert_eq!(
            setting("appearance.motion").unwrap().kind.value(&config),
            Some(Value::from("custom"))
        );
        assert_eq!(
            setting("animation.damping").unwrap().kind.value(&config),
            Some(Value::Integer(86))
        );
    }
    let (config, problems) = layers(
        &[
            "animation.damping = 20\nappearance.motion = 'custom'",
            "appearance.motion = 'smooth'",
            "animation.damping = 19",
            "animation.damping = 101",
            "animation.damping = 0.8",
        ],
        MIGRATIONS,
    );
    assert_eq!(
        problems.iter().map(Vec::len).collect::<Vec<_>>(),
        [0, 0, 1, 1, 1]
    );
    assert_eq!(config.spring_damping, 20);
    assert_eq!(config.animation_timings().damping, 1.0);
    let (config, problems) = one(
        "reduced_motion = true\nappearance.motion = 'custom'\nanimation.damping = 100\nanimation.speed = 200",
    );
    assert!(problems.is_empty());
    let timings = config.animation_timings();
    assert_eq!(timings.motion, Mode::Reduced);
    assert_eq!(timings.for_motion(timings.expand), ms(40));
}

#[test]
fn animation_speed_scales_transitions_not_interaction_delays() {
    let (config, problems) = one(
        "[animation]\nspeed = 200\n\n[timings]\nhover = 120\nexpand = 200\nsurface_change = 240\ncollapse = 160\ngrace = 250\nosd = 1200",
    );

    assert!(problems.is_empty());
    assert_eq!(config.animation_duration(ms(220)), ms(110));
    assert_eq!(
        config.animation_timings(),
        Timings {
            hover: ms(120),
            expand: ms(100),
            surface_change: ms(120),
            collapse: ms(80),
            reduced_fade: ms(40),
            grace: ms(250),
            ..Timings::default()
        }
    );
    assert_eq!(config.osd, ms(1200));
    assert_eq!(scale_animation(ms(200), 50), ms(400));
}

// the README's and this module's examples, as v0.1 read them
#[test]
fn a_v0_1_file_loads_unchanged() {
    let text = r#"
            reduced_motion = true   # trailing comment
            clock = "12h"

            [timings]   # milliseconds
            hover = 100
            expand = 200
            surface_change = 260
            collapse = 160
            grace = 300
            osd = 1_000

            [ theme ]
            palette = "~/Pictures/wall # 1.jpg"

            [modules]   # every Module is on unless turned off here; `island` cannot be
            media = false
            timer = true
            island = true
        "#;

    let (config, problems) = one(text);

    assert_eq!(problems, vec![]);
    assert_eq!(
        config,
        Config {
            island: Timings {
                motion: Mode::Reduced,
                hover: ms(100),
                expand: ms(200),
                surface_change: ms(260),
                collapse: ms(160),
                grace: ms(300),
                ..Timings::default()
            },
            osd: ms(1000),
            palette: Some(String::from("/home/you/Pictures/wall # 1.jpg")),
            clock: Hours::Twelve,
            off: vec!["dictation", "idle", "screen-time", "media"],
            apps: BTreeMap::new(),
            gestures: BTreeMap::new(),
            pinned: Vec::new(),
            wallpapers: None,
            calendars: Vec::new(),
            location: None,
            place: None,
            units: Units::Metric,
            outputs: BTreeMap::new(),
            ..Config::default()
        }
    );
    assert!(config.off("media"));
    assert!(!config.off("timer"));

    assert_eq!(one(&defaults()), (Config::default(), vec![]));
}

// the wiki's Configuration page shows what the registry says, so the docs cannot drift from the keys
#[test]
fn the_wiki_shows_the_defaults() {
    let page = include_str!("../../docs/wiki/Configuration.md");
    let start = page
        .find("```toml\n")
        .expect("Configuration page shows the config")
        + 8;
    let shown = &page[start..][..page[start..].find("```").unwrap()];

    assert_eq!(
        shown,
        defaults(),
        "paste `cargo run -- config defaults` into docs/wiki/Configuration.md"
    );
}

// every key v0.1 and the Modules since read is in the registry, so none became unknown
#[test]
fn every_key_is_in_the_registry() {
    let keys: Vec<&str> = settings().map(|setting| setting.key).collect();

    assert_eq!(
        keys,
        [
            "reduced_motion",
            "clock",
            "timings.hover",
            "timings.expand",
            "timings.surface_change",
            "timings.collapse",
            "timings.grace",
            "timings.osd",
            "theme.palette",
            "shell.mode",
            "shell.edge",
            "shell.align",
            "shell.interaction_volume",
            "appearance.tone",
            "appearance.finish",
            "appearance.glass_tint",
            "appearance.tone_mode",
            "appearance.light_at",
            "appearance.dark_at",
            "appearance.profile",
            "appearance.profile_mode",
            "appearance.day_profile",
            "appearance.night_profile",
            "appearance.shape",
            "appearance.opacity",
            "appearance.spacing",
            "appearance.radius",
            "appearance.blur_enabled",
            "appearance.accent",
            "appearance.custom_accent",
            "appearance.surface",
            "appearance.foreground",
            "appearance.gradient_end",
            "appearance.gradient_angle",
            "appearance.noise",
            "appearance.ambient",
            "appearance.app_overrides",
            "appearance.sync",
            "appearance.accessibility",
            "animation.damping",
            "animation.speed",
            "appearance.motion",
            "appearance.font",
            "appearance.icon_theme",
            "appearance.cursor_theme",
            "appearance.scale",
            "island.edge",
            "island.align",
            "island.layout",
            "island.priorities",
            "island.width",
            "island.height",
            "island.autohide",
            "island.reserve",
            "island.wheel",
            "island.device_events",
            "bar.on",
            "bar.width",
            "rest.clock",
            "rest.battery",
            "rest.peek.battery",
            "rest.peek.weather",
            "rest.peek.agenda",
            "privacy.indicators",
            "clipboard.exclude",
            "banners.entrance",
            "modules",
            "windows.apps",
            "dock.pinned",
            "dock.edge",
            "dock.align",
            "dock.autohide",
            "dock.reserve",
            "dock.magnification",
            "dock.size",
            "dock.merge",
            "battery.low",
            "battery.critical",
            "battery.critical_action",
            "media.artwork_shape",
            "media.visualizer",
            "media.lyrics",
            "timer.pomodoro.work",
            "timer.pomodoro.break",
            "timer.pomodoro.long_break",
            "timer.pomodoro.rounds",
            "live.stale",
            "brightness.backend",
            "osd.layout",
            "notifications.sound",
            "notifications.fullscreen_silence",
            "notifications.sound_file",
            "notifications.sound_volume",
            "notifications.sound_low",
            "notifications.sound_normal",
            "notifications.sound_critical",
            "notifications.rules",
            "desk.clock",
            "desk.clock_corner",
            "desk.media",
            "desk.weather",
            "desk.agenda",
            "desk.agenda_titles",
            "desk.media_titles",
            "desk.notes",
            "desk.resources",
            "desk.edit",
            "desk.place",
            "controls.tiles",
            "wallpaper.directory",
            "wallpaper.density",
            "wallpaper.collections",
            "wallpaper.per_monitor",
            "wallpaper.transition",
            "wallpaper.moving",
            "wallpaper.parallax",
            "wallpaper.gradient",
            "wallpaper.glow",
            "wallpaper.transition_duration",
            "launcher.actions",
            "launcher.commands",
            "launcher.style",
            "launcher.quicklinks",
            "calendar.week_start",
            "calendar.paths",
            "calendar.reminder",
            "calendar.subscriptions",
            "calendar.subscription_interval",
            "weather.location",
            "weather.place",
            "weather.units",
            "capture.annotate",
            "recording.quality",
            "recording.encoder",
            "recording.device",
            "screen-time.limit",
            "screen-time.titles",
            "gestures",
            "dictate.insert",
            "dictate.never_in",
            "night-light.mode",
            "night-light.temperature",
            "night-light.sunset",
            "night-light.sunrise",
            "focus.dnd",
            "focus.caffeine",
            "focus.night_light",
            "focus.auto",
            "lock.backdrop",
            "lock.placement",
            "lock.clock_layout",
            "lock.widgets",
            "lock.clock_size",
            "lock.avatar",
            "lock.depth",
            "lock.animated",
            "lock.spectrum",
            "lock.media",
            "lock.pam_service",
            "lock.grace",
            "sddm.theme",
            "sddm.background",
            "sddm.background_path",
            "sddm.surface",
            "sddm.blur",
            "sddm.dim",
            "sddm.sync",
            "idle.dim",
            "idle.lock",
            "idle.screen_off",
            "idle.suspend",
            "settings.health_notice",
            "ui.describe",
            "hooks.lock",
            "hooks.unlock",
            "hooks.wallpaper",
            "hooks.tone",
            "hooks.charger",
            "hooks.suspend",
            "hooks.resume",
            "hooks.started",
            "hooks.dnd",
            "hooks.power_profile",
            "hooks.logout",
            "hooks.reboot",
            "hooks.poweroff",
            "hooks.timeout",
        ]
    );
    assert_eq!(
        settings()
            .filter(|setting| setting.tail.restart)
            .map(|setting| setting.key)
            .collect::<Vec<_>>(),
        ["appearance.font", "modules", "brightness.backend"]
    );
    assert_eq!(
        settings()
            .filter(|setting| setting.tail.per_output)
            .map(|setting| setting.key)
            .collect::<Vec<_>>(),
        [
            "reduced_motion",
            "clock",
            "appearance.tone",
            "appearance.finish",
            "appearance.glass_tint",
            "appearance.shape",
            "appearance.opacity",
            "appearance.spacing",
            "appearance.radius",
            "appearance.blur_enabled",
            "appearance.accent",
            "appearance.custom_accent",
            "appearance.surface",
            "appearance.foreground",
            "appearance.gradient_end",
            "appearance.gradient_angle",
            "appearance.noise",
            "appearance.ambient",
            "animation.speed",
            "appearance.motion",
            "appearance.scale",
            "island.layout",
            "bar.width",
            "rest.clock",
            "rest.battery",
            "rest.peek.battery",
            "rest.peek.weather",
            "rest.peek.agenda",
            "desk.clock",
            "desk.clock_corner",
            "desk.media",
            "desk.weather",
            "desk.agenda",
            "desk.agenda_titles",
            "desk.media_titles",
            "desk.notes",
            "desk.resources",
            "desk.edit",
            "desk.place",
            "lock.placement",
            "lock.clock_layout",
            "lock.widgets",
            "lock.clock_size",
            "lock.avatar"
        ]
    );

    // `Config::on` copies an output's value over the layer below, whole unless the kind merges
    // its table face by face, and `pending` reads only the global one
    for setting in settings().filter(|setting| setting.tail.per_output) {
        assert!(
            !setting.tail.restart,
            "{} cannot be per output",
            setting.key
        );
        assert!(
            !setting.kind.table() || matches!(setting.kind, Kind::DeskPlaces(_)),
            "{} would stand over the layer below whole",
            setting.key
        );
    }
}

// "desk.notes": off by default, and off is a Desk with no card and no file read
#[test]
fn the_desk_notes_card_is_off_until_its_key_says_otherwise() {
    let (config, problems) = one("desk.notes = true");

    assert!(problems.is_empty(), "{problems:?}");
    assert!(config.desk_notes);
    assert!(!Config::default().desk_notes);

    let setting = settings()
        .find(|setting| setting.key == "desk.notes")
        .expect("desk.notes is a setting");

    assert!(
        matches!(setting.kind, Kind::Switch(_)),
        "desk.notes is a switch"
    );
    assert!(setting.tail.per_output);
    assert!(!setting.tail.restart);
}

// "desk.place": a face's place is read as `face = { x, y }`, an output's own stands over the
// layer below face by face, and a face the Desk has not is refused, keeping the rest
#[test]
fn desk_places_name_the_faces_that_stand_and_no_others() {
    let (config, problems) =
        one("[desk.place]\nclock = { x = 40, y = 500 }\nnotes = { x = 10, y = 20 }");

    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(config.desk_place["clock"], Spot::new(40, 500));
    assert_eq!(config.desk_place["notes"], Spot::new(10, 20));
    assert_eq!(config.on("eDP-1").desk_place, config.desk_place);
    assert!(Config::default().desk_place.is_empty());

    // an output's own place stands over the global one, and the faces it does not name stay
    let (config, problems) = layers(
        &[
            "[desk.place]\nclock = { x = 40, y = 500 }\nnotes = { x = 10, y = 20 }",
            "[output.\"eDP-1\".desk.place]\nclock = { x = 1, y = 2 }",
        ],
        MIGRATIONS,
    );

    for problems in &problems {
        assert!(problems.is_empty(), "{problems:?}");
    }

    let output = config.on("eDP-1");

    assert_eq!(output.desk_place["clock"], Spot::new(1, 2));
    assert_eq!(output.desk_place["notes"], Spot::new(10, 20));
    assert_eq!(config.desk_place["clock"], Spot::new(40, 500));
    assert_eq!(
        config.on("HDMI-A-1").desk_place["clock"],
        Spot::new(40, 500)
    );

    // a face the Desk has not refuses the table whole, so no half-read places stand
    let (config, problems) =
        one("[desk.place]\nclok = { x = 1, y = 2 }\nagenda = { x = 3, y = 4 }");

    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].0, 1);
    assert!(
        problems[0]
            .1
            .starts_with("desk.place: unknown face \"clok\"")
    );

    assert!(config.desk_place.is_empty(), "{:?}", config.desk_place);

    // and a place that is no whole px is one the drag never writes, and the file may not give
    let (_, problems) = one("[desk.place]\nclock = { x = 1.5, y = 2 }");

    assert_eq!(problems.len(), 1, "{problems:?}");

    assert_eq!(
        problems[0].1,
        "desk.place: clock: expected x as whole px, -100000-100000 away"
    );
}

#[test]
fn combined_shell_uses_its_own_anchor_without_changing_separate_placements() {
    let config = Config {
        island_place: Placement {
            anchor: Anchor {
                edge: Edge::Left,
                along: Along::Right,
            },
            autohide: true,
            reserve: true,
        },
        dock_place: Placement {
            anchor: Anchor {
                edge: Edge::Bottom,
                along: Along::Left,
            },
            autohide: true,
            reserve: false,
        },
        shell: ShellConfig {
            mode: ShellMode::Combined,
            interaction_volume: 0,
            anchor: Anchor {
                edge: Edge::Bottom,
                along: Along::Right,
            },
        },
        ..Config::default()
    };

    let island = config.island_placement();
    assert_eq!(island.anchor, config.shell.anchor);
    assert!(island.autohide && island.reserve);
    let dock = config.dock_placement();
    assert_eq!(dock.anchor, config.shell.anchor);
    assert!(dock.autohide);
    assert!(!dock.reserve);
    assert_eq!(config.island_place.anchor.edge, Edge::Left);
    assert_eq!(config.island_place.anchor.along, Along::Right);
    assert_eq!(config.dock_place.anchor.edge, Edge::Bottom);
    assert_eq!(config.dock_place.anchor.along, Along::Left);
}

#[test]
fn separate_shell_uses_its_own_saved_placements() {
    let mut config = Config::default();
    config.island_place.anchor.edge = Edge::Right;
    config.dock_place.anchor.along = Along::Left;
    config.shell.anchor = Anchor {
        edge: Edge::Bottom,
        along: Along::Right,
    };

    assert_eq!(config.island_placement(), config.island_place);
    assert_eq!(config.dock_placement(), config.dock_place);
}

// what a key reads it gives back, so its default and its docs are what the config holds
#[test]
fn each_kind_reads_back_what_it_gives() {
    let config = Config::default();

    for setting in settings() {
        let shown = setting.kind.value(&config);
        let example = setting
            .tail
            .example
            .map(|example| example.parse::<Value>().unwrap());

        assert!(
            shown.is_some() != example.is_some(),
            "{}: a default or an example, not both",
            setting.key
        );

        // given back as read, like an id with its `.desktop`, which reads the same again
        let mut read = Config::default();
        let given = shown.or(example).unwrap();
        assert_eq!(
            setting.kind.set(&mut read, &given, None),
            Ok(()),
            "{}",
            setting.key
        );

        let value = setting.kind.value(&read).expect(setting.key);
        let mut again = Config::default();
        assert_eq!(
            setting.kind.set(&mut again, &value, None),
            Ok(()),
            "{}",
            setting.key
        );
        assert_eq!(again, read, "{}", setting.key);
    }
}

// a key read only at start keeps its running value, and a change to it is pending
#[test]
fn a_restart_key_keeps_its_running_value() {
    let running = one("[modules]\nmedia = false\ntimer = false").0;
    let read = one("clock = \"12h\"\n[modules]\ntimer = false\nbattery = false").0;

    assert_eq!(
        pending(&running, &read),
        ["modules.battery", "modules.media"]
    );
    assert_eq!(pending(&running, &running), Vec::<String>::new());

    let next = restarted(&running, read);
    assert_eq!(next.clock, Hours::Twelve);
    assert_eq!(
        next.off,
        ["dictation", "idle", "screen-time", "media", "timer"]
    );
}

#[test]
fn lock_appearance_respects_output_and_size_limits() {
    let (config, problems) = one("[output.external.lock]\nclock_size = 64\navatar = false");
    assert!(problems.is_empty());
    assert_eq!(config.lock_clock_size, 112);
    assert!(config.lock_avatar);
    let external = config.on("external");
    assert_eq!(external.lock_clock_size, 64);
    assert!(!external.lock_avatar);
    for value in ["63", "113", "90.5"] {
        let (config, problems) = one(&format!("lock.clock_size = {value}"));
        assert!(!problems.is_empty());
        assert_eq!(config.lock_clock_size, 112);
    }
}

#[test]
fn lock_media_requires_explicit_details() {
    for (value, expected) in [
        ("", LockMedia::Controls),
        ("controls", LockMedia::Controls),
        ("details", LockMedia::Details),
        ("off", LockMedia::Off),
    ] {
        let (config, problems) = one(&format!("lock.media = {value:?}"));
        assert_eq!(problems.is_empty(), !value.is_empty());
        assert_eq!(config.lock_media, expected);
    }
    assert_eq!(Config::default().lock_media, LockMedia::Controls);
}

#[test]
fn pam_service_accepts_file_names_and_rejects_paths() {
    let (config, problems) = one("lock.pam_service = \"login\"");
    assert!(problems.is_empty());
    assert_eq!(config.lock_pam, Some(String::from("login")));

    let (config, problems) = one("lock.pam_service = \"kanade-lock_2.x\"");
    assert!(problems.is_empty());
    assert_eq!(config.lock_pam, Some(String::from("kanade-lock_2.x")));

    let (config, problems) = one("lock.pam_service = \"\"");
    assert!(problems.is_empty());
    assert_eq!(config.lock_pam, None);

    let rejected = [
        "/etc/pam.d/login",
        "../login",
        "sub/login",
        ".login",
        "-login",
        "login with spaces",
    ];
    for bad in rejected {
        let (_, problems) = one(&format!("lock.pam_service = {bad:?}"));
        assert_eq!(
            problems,
            said(&[(
                1,
                "lock.pam_service: expected a PAM service file name, not a path"
            )]),
            "should reject {bad}"
        );
    }

    let too_long = "a".repeat(65);
    let (_, problems) = one(&format!("lock.pam_service = {too_long:?}"));
    assert_eq!(
        problems,
        said(&[(
            1,
            "lock.pam_service: expected a PAM service file name, not a path"
        )])
    );

    let (_, problems) = one("lock.pam_service = 123");
    assert_eq!(
        problems,
        said(&[(
            1,
            "lock.pam_service: expected a PAM service file name, not a path"
        )])
    );
}

/*
 * an output's value wins over the global one from any layer, and output values layer like
 * global ones; another output, or one not named, reads the global value
 */
#[test]
fn an_output_overrides_the_global_value_from_any_layer() {
    let first = "clock = \"12h\"\n[output.eDP-1]\nclock = \"24h\"";
    let second = "clock = \"12h\"\n[output.\"HDMI-A-1\"]\nclock = \"24h\"";
    let third = "clock = \"24h\"\noutput.HDMI-A-1.clock = \"12h\"\n[output.DP-2]";

    let (config, problems) = layers(&[first, second, third], MIGRATIONS);

    assert_eq!(problems, [vec![], vec![], vec![]]);
    assert_eq!(config.clock, Hours::TwentyFour);
    assert_eq!(config.on("eDP-1").clock, Hours::TwentyFour);
    assert_eq!(config.on("HDMI-A-1").clock, Hours::Twelve);
    assert_eq!(config.on("DP-1").clock, Hours::TwentyFour);

    // an empty table sets nothing, so that output reads the global config itself
    assert!(matches!(config.on("DP-2"), Cow::Borrowed(_)));
    assert_eq!(config.outputs.len(), 2);

    // only the overridden key differs
    let edp = one("clock = \"12h\"\ntimings.hover = 90\noutput.eDP-1.clock = \"24h\"").0;
    assert_eq!(
        *edp.on("eDP-1"),
        Config {
            clock: Hours::TwentyFour,
            ..edp.clone()
        }
    );
}

// the interface scale is resolved per output, the global one where an output sets none
#[test]
fn the_interface_scale_routes_each_output_over_the_global_one() {
    let (config, problems) = one("appearance.scale = 125\noutput.eDP-1.appearance.scale = 80");

    assert_eq!(problems, vec![]);
    assert_eq!(config.appearance.scale, 125);
    assert_eq!(config.on("eDP-1").appearance.scale, 80);
    assert_eq!(config.on("eDP-1").appearance.ui_scale(), 0.8);
    assert_eq!(config.on("HDMI-A-1").appearance.ui_scale(), 1.25);
    assert_eq!(
        ui_scales(&config),
        (1.25, vec![(String::from("eDP-1"), 0.8)])
    );
}

#[test]
fn motion_settings_parse_as_output_overrides() {
    let (config, problems) = one(r#"
        reduced_motion = false
        animation.speed = 125
        appearance.motion = "bouncy"
        [output.eDP-1]
        reduced_motion = true
        animation.speed = 200
        appearance.motion = "smooth"
    "#);
    assert!(problems.is_empty(), "{problems:?}");
    // The runtime may override reduced motion from the environment.
    assert_eq!(config.outputs["eDP-1"].values.island.motion, Mode::Reduced);
    let local = config.on("eDP-1");
    assert_eq!(local.animation_speed, 200);
    assert_eq!(local.island.damping, Bounce::named("smooth").damping());
    let other = config.on("DP-1");
    assert_eq!(other.island.motion, Mode::Spring);
    assert_eq!(other.animation_speed, 125);
    assert_eq!(other.island.damping, Bounce::named("bouncy").damping());
}

// an override on every connected output hides the global Rest, and one on an absent output shows nowhere
#[test]
fn rests_follow_the_outputs_there_are() {
    let (config, _) =
        one("rest.clock = false\noutput.eDP-1.rest.clock = true\noutput.DP-9.rest.clock = true");

    assert!(config.rests(["eDP-1"]).iter().all(|rest| rest.clock));
    assert!(
        config
            .rests(["eDP-1", "HDMI-A-1"])
            .iter()
            .any(|rest| !rest.clock)
    );
    assert!(config.rests(["HDMI-A-1"]).iter().all(|rest| !rest.clock));
    assert_eq!(config.rests([]), [config.rest]);
}

// a key no output may set, or a bad value, keeps what the layers below gave that output
#[test]
fn a_bad_output_key_keeps_what_is_below_and_says_where() {
    let first = "[output.eDP-1]\nclock = \"12h\"";
    let second = r#"
[output.eDP-1]
clock = "13h"
animation.damping = 86
timings.hover = 90
teleport = 1
modules.media = false
[output.DP-1]
theme = 1
[output]
HDMI-A-1 = "12h"
"#;

    let (config, problems) = layers(&[first, second], MIGRATIONS);

    assert_eq!(config.on("eDP-1").clock, Hours::Twelve);
    assert_eq!(
        *config.on("eDP-1"),
        Config {
            clock: Hours::Twelve,
            ..config.clone()
        }
    );
    assert_eq!(config.on("DP-1").clock, Hours::TwentyFour);
    assert_eq!(
        problems[1],
        said(&[
            (
                3,
                "output.eDP-1.clock: expected \"24h\" or \"12h\", found \"13h\""
            ),
            (
                4,
                "output.eDP-1.animation.damping: cannot be set per output"
            ),
            (5, "output.eDP-1.timings.hover: cannot be set per output"),
            (6, "unknown key output.eDP-1.teleport"),
            (7, "output.eDP-1.modules: cannot be set per output"),
            (9, "output.DP-1.theme: expected a table"),
            (11, "output.HDMI-A-1: expected a table"),
        ])
    );

    assert_eq!(
        one("output = 1").1,
        said(&[(1, "output: expected a table of outputs")])
    );
}

// each overridden output's config is resolved once, as `Config::on` gives it
#[test]
fn the_config_in_effect_resolves_each_output_once() {
    let config = one("clock = \"12h\"\noutput.eDP-1.clock = \"24h\"").0;
    let effect = Effect::new(config.clone());

    assert_eq!(*effect.outputs["eDP-1"], *config.on("eDP-1"));
    assert_eq!(effect.outputs.len(), 1);
    assert_eq!(*effect.config, config);
}

#[test]
fn real_toml_reads_dotted_keys_inline_tables_and_escapes() {
    let text = r#"
            timings.hover = 90
            theme = { palette = "a \"b\" \\c\t" }
            modules.media = false
        "#;

    let (config, problems) = one(text);

    assert_eq!(problems, vec![]);
    assert_eq!(config.island.hover, ms(90));
    assert_eq!(config.palette.as_deref(), Some("a \"b\" \\c\t"));
    assert_eq!(config.off, ["dictation", "idle", "screen-time", "media"]);
}

// a later file wins key by key; a table it leaves out keeps what is below
#[test]
fn later_layers_win_and_tables_merge() {
    let first = "clock = \"12h\"\n[timings]\nhover = 100\nexpand = 200\n[modules]\nmedia = false\ntimer = false";
    let second = "[timings]\nexpand = 300\n[modules]\ntimer = true\nbattery = false";
    let third = "[theme]\npalette = \"/a.png\"";

    let (config, problems) = layers(&[first, second, third], MIGRATIONS);

    assert_eq!(problems, [vec![], vec![], vec![]]);
    assert_eq!(config.clock, Hours::Twelve);
    assert_eq!(config.island.hover, ms(100));
    assert_eq!(config.island.expand, ms(300));
    assert_eq!(config.palette.as_deref(), Some("/a.png"));
    assert_eq!(
        config.off,
        ["dictation", "idle", "screen-time", "media", "battery"]
    );
}

// what a bad key would have set stays as the layers below left it
#[test]
fn a_bad_key_keeps_what_is_below_and_says_where() {
    let first = "[timings]\nhover = 100\nosd = 1000";
    let second = r#"
clock = "13h"
[timings]
hover = 0
expand = -5
grace = 300
osd = "900"
speed = 3
[colors]
osd = 900
[theme]
palette = 1
[modules]
island = false
teleport = false
media = 0
battery = false
"#;

    let (config, problems) = layers(&[first, second], MIGRATIONS);

    assert_eq!(config.island.hover, ms(100));
    assert_eq!(config.island.expand, Timings::default().expand);
    assert_eq!(config.island.grace, ms(300));
    assert_eq!(config.osd, ms(1000));
    assert_eq!(config.palette, None);
    assert_eq!(config.clock, Hours::TwentyFour);
    assert_eq!(config.off, ["dictation", "idle", "screen-time", "battery"]);
    assert_eq!(
        problems[1],
        said(&[
            (2, "clock: expected \"24h\" or \"12h\", found \"13h\""),
            (4, "timings.hover: 0 is outside 1-60000 ms"),
            (5, "timings.expand: -5 is outside 1-60000 ms"),
            (7, "timings.osd: expected milliseconds"),
            (8, "unknown key timings.speed"),
            (9, "unknown key colors"),
            (12, "theme.palette: expected a \"path\""),
            (14, "modules.island: the core module cannot be turned off"),
            (15, "unknown module modules.teleport"),
            (16, "modules.media: expected true or false"),
        ])
    );
}

// a typo names the key it is close to, in a section or per output; one far from any names none
#[test]
fn an_unknown_key_names_the_nearest() {
    let text =
        "clok = \"12h\"\n[timings]\nhovr = 300\n[output.\"eDP-1\"]\nclok = \"12h\"\nteleport = 1";
    let (_, problems) = one(text);

    assert_eq!(
        problems,
        said(&[
            (1, "unknown key clok, did you mean clock?"),
            (3, "unknown key timings.hovr, did you mean timings.hover?"),
            (5, "unknown key output.eDP-1.clok, did you mean clock?"),
            (6, "unknown key output.eDP-1.teleport"),
        ])
    );
}

// a later file overrides an app id below it, and keeps the others
#[test]
fn app_overrides_merge_by_app_id() {
    let first = "[windows.apps]\ncode = \"code-oss\"\nsteam_app_1 = \"game.desktop\"";
    let second =
        "windows.apps.code = \"com.visualstudio.code.desktop\"\nwindows.apps.zed = \"dev.zed.Zed\"";
    let third = "[windows.apps]\nok = \"ok\"\nbad = 2";

    let (config, problems) = layers(&[first, second, third], MIGRATIONS);

    assert_eq!(problems[..2], [vec![], vec![]]);
    assert_eq!(
        problems[2],
        said(&[(1, "windows.apps: bad: expected a \"desktop file id\"")])
    );
    assert_eq!(
        config.apps,
        BTreeMap::from([
            (
                String::from("code"),
                String::from("com.visualstudio.code.desktop")
            ),
            (String::from("steam_app_1"), String::from("game.desktop")),
            (String::from("zed"), String::from("dev.zed.Zed.desktop")),
        ])
    );

    // a bad one keeps all of its file's below
    assert!(!config.apps.contains_key("ok"));

    assert_eq!(
        one("windows.apps = 1").1,
        said(&[(
            1,
            "windows.apps: expected a table of app id = \"desktop file id\""
        )])
    );
}

// a later file's list replaces the one below
#[test]
fn pinned_apps_are_a_list_a_later_file_replaces() {
    let first = "[dock]\npinned = [\"firefox\", \"kitty.desktop\"]";
    let second = "dock.pinned = [\"org.kde.dolphin\", \"zed\", \"zed.desktop\"]";

    let (config, problems) = layers(&[first, second], MIGRATIONS);

    assert_eq!(problems, [vec![], vec![]]);
    assert_eq!(config.pinned, ["org.kde.dolphin.desktop", "zed.desktop"]);

    let (config, _) = layers(&[first], MIGRATIONS);
    assert_eq!(config.pinned, ["firefox.desktop", "kitty.desktop"]);

    // a bad one keeps the list below
    let (config, problems) = layers(&[first, "dock.pinned = [\"a\", 2]"], MIGRATIONS);
    assert_eq!(config.pinned, ["firefox.desktop", "kitty.desktop"]);
    assert_eq!(
        problems[1],
        said(&[(1, "dock.pinned: expected a \"desktop file id\", found 2")])
    );

    assert_eq!(
        one("dock.pinned = \"firefox\"").1,
        said(&[(1, "dock.pinned: expected a list of \"desktop file id\"s")])
    );
}

// `[[notifications.rules]]` reads as a list a later file replaces; a bad rule keeps the list
// below and says where
#[test]
fn notification_rules_are_a_list_a_later_file_replaces() {
    let first = "[[notifications.rules]]\napp = \"Slack\"\nbanner = false\n\n[[notifications.rules]]\nsummary = \"battery\"\nbypass_dnd = true\n";

    let (config, problems) = one(first);
    assert_eq!(problems, vec![]);
    assert_eq!(config.notification_rules.len(), 2);
    assert_eq!(config.notification_rules[0].app.as_deref(), Some("Slack"));
    assert_eq!(config.notification_rules[1].bypass_dnd, Some(true));

    let (config, problems) = layers(
        &[
            first,
            "\n[[notifications.rules]]\napp = \"Mail\"\nsumary = \"x\"\n",
        ],
        MIGRATIONS,
    );
    assert_eq!(config.notification_rules.len(), 2);
    assert_eq!(problems[1].len(), 1);
    assert_eq!(problems[1][0].0, 2);
    assert!(
        problems[1][0]
            .1
            .starts_with("notifications.rules: rule 1: unknown key sumary"),
        "{:?}",
        problems[1]
    );

    let (config, problems) = layers(
        &[first, "[[notifications.rules]]\ncategory = \"email\"\n"],
        MIGRATIONS,
    );
    assert_eq!(problems, [vec![], vec![]]);
    assert_eq!(config.notification_rules.len(), 1);
    assert_eq!(
        config.notification_rules[0].category.as_deref(),
        Some("email")
    );
}

// `[[launcher.quicklinks]]` reads as a list a later file replaces; a bad one keeps the list
// below and says where
#[test]
fn quicklinks_are_a_list_a_later_file_replaces() {
    let first = "[[launcher.quicklinks]]\ntitle = \"GitHub\"\nurl = \"https://github.com\"\n\n[[launcher.quicklinks]]\ntitle = \"Editor\"\nargv = [\"code\"]\n";

    let (config, problems) = one(first);
    assert_eq!(problems, vec![]);
    assert_eq!(config.quicklinks.len(), 2);
    assert_eq!(config.quicklinks[0].title, "GitHub");
    assert!(
        matches!(&config.quicklinks[1].target, quicklinks_cfg::Target::Argv(argv) if argv == &["code"])
    );

    let (config, problems) = layers(
        &[
            first,
            "\n[[launcher.quicklinks]]\ntitle = \"Bad\"\nurl = \"a\"\nargv = [\"b\"]\n",
        ],
        MIGRATIONS,
    );
    assert_eq!(
        config.quicklinks.len(),
        2,
        "a bad layer keeps the list below"
    );
    assert_eq!(problems[1].len(), 1);
    assert!(
        problems[1][0]
            .1
            .starts_with("launcher.quicklinks: quicklink 1: set"),
        "{:?}",
        problems[1]
    );

    let (config, problems) = layers(
        &[
            first,
            "[[launcher.quicklinks]]\ntitle = \"Mail\"\nurl = \"https://mail\"\n",
        ],
        MIGRATIONS,
    );
    assert_eq!(problems, [vec![], vec![]]);
    assert_eq!(config.quicklinks.len(), 1);
    assert_eq!(config.quicklinks[0].title, "Mail");
}

// no shell is run for a quicklink's argv, so a leading `~/` in a word is the home directory, as
// it is for a `hooks` program; only a leading one
#[test]
fn a_quicklink_argv_expands_a_leading_home() {
    let text = r#"[[launcher.quicklinks]]
title = "Notes"
argv = ["kitty", "-e", "vim", "~/notes.md", "x~/y"]
"#;
    let (config, problems) = one(text);

    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        matches!(
            &config.quicklinks[0].target,
            quicklinks_cfg::Target::Argv(argv)
                if argv == &["kitty", "-e", "vim", "/home/you/notes.md", "x~/y"]
        ),
        "{:?}",
        config.quicklinks[0].target
    );
}

// a path list expands `~/`, keeps each once, and a later file's replaces the one below
#[test]
fn calendar_paths_are_a_list_of_paths() {
    let first = "calendar.paths = [\"~/cal\", \"/srv/a.ics\", \"/home/you/cal\"]";
    let (config, problems) = layers(&[first], MIGRATIONS);

    assert_eq!(problems, [vec![]]);
    assert_eq!(config.calendars, ["/home/you/cal", "/srv/a.ics"]);

    let (config, _) = layers(&[first, "[calendar]\npaths = [\"/b.ics\"]"], MIGRATIONS);
    assert_eq!(config.calendars, ["/b.ics"]);

    let (config, problems) = layers(&[first, "calendar.paths = [\"\"]"], MIGRATIONS);
    assert_eq!(config.calendars, ["/home/you/cal", "/srv/a.ics"]);
    assert_eq!(
        problems[1],
        said(&[(1, "calendar.paths: expected a \"path\", found \"\"")])
    );
    assert_eq!(
        one("calendar.paths = \"~/cal\"").1,
        said(&[(1, "calendar.paths: expected a list of \"path\"s")])
    );
}

// a feed is https, `webcal://` read as it, and a refusal never repeats the address, which may
// hold a secret
#[test]
fn a_subscription_is_https_and_a_refusal_names_no_address() {
    let (config, problems) = one(
        "calendar.subscriptions = [\"webcal://example.org/a.ics?token=s3cret\", \"HTTPS://example.org/b.ics\", \"https://example.org/b.ics\"]\ncalendar.subscription_interval = 45",
    );

    assert_eq!(problems, vec![]);
    assert_eq!(
        config.subscriptions,
        [
            "https://example.org/a.ics?token=s3cret",
            "https://example.org/b.ics"
        ]
    );
    assert_eq!(config.subscription_interval, 45);

    for bad in [
        "http://example.org/s3cret.ics",
        "ftp://example.org/s3cret.ics",
        "https:///s3cret",
        "https://exa mple.org/s3cret",
        "s3cret",
    ] {
        let (config, problems) = one(&format!("calendar.subscriptions = [\"{bad}\"]"));

        assert!(config.subscriptions.is_empty(), "{bad}");
        assert_eq!(problems.len(), 1, "{bad}");
        assert!(!problems[0].1.contains("s3cret"), "{}", problems[0].1);
    }

    assert_eq!(
        one("calendar.subscription_interval = 10").1,
        said(&[(
            1,
            "calendar.subscription_interval: 10 is outside 30-1440 min"
        )])
    );
}

// a time is "HH:MM" on a 24 hour clock and a temperature whole kelvin in range; anything else
// keeps what was below
#[test]
fn the_night_light_takes_times_of_day_and_kelvin_in_range() {
    let first = "[night-light]\nmode = \"schedule\"\ntemperature = 3400\nsunset = \"21:30\"\nsunrise = \" 06:05 \"";
    let (config, problems) = layers(&[first], MIGRATIONS);
    let evening = DayTime {
        hour: 21,
        minute: 30,
    };

    assert_eq!(problems, [vec![]]);
    assert_eq!(config.night_light.mode, NightMode::Schedule);
    assert_eq!(config.night_light.temperature, 3400);
    assert_eq!(config.night_light.sunset, Some(evening));
    assert_eq!(
        config.night_light.sunrise,
        Some(DayTime { hour: 6, minute: 5 })
    );
    assert_eq!(evening.to_string(), "21:30");

    for bad in [
        "\"24:00\"",
        "\"23:60\"",
        "\"7:00\"",
        "\"07:0\"",
        "\"0700\"",
        "\"-1:00\"",
        "\"+1:00\"",
        "\"\"",
        "2100",
    ] {
        let (config, problems) =
            layers(&[first, &format!("night-light.sunset = {bad}")], MIGRATIONS);

        assert_eq!(config.night_light.sunset, Some(evening), "{bad}");
        assert_eq!(
            problems[1],
            said(&[(1, &format!("night-light.sunset: {}", DayTime::EXPECTED))]),
            "{bad}"
        );
    }

    for (bad, why) in [
        ("999", "999 is outside 1000-6500 K"),
        ("6501", "6501 is outside 1000-6500 K"),
        ("-4000", "-4000 is outside 1000-6500 K"),
        ("4000.5", "expected whole kelvin"),
        ("\"4000\"", "expected whole kelvin"),
    ] {
        let (config, problems) = layers(
            &[first, &format!("night-light.temperature = {bad}")],
            MIGRATIONS,
        );

        assert_eq!(config.night_light.temperature, 3400, "{bad}");
        assert_eq!(
            problems[1],
            said(&[(1, &format!("night-light.temperature: {why}"))]),
            "{bad}"
        );
    }

    for edge in ["1000", "6500"] {
        let (_, problems) = layers(
            &[first, &format!("night-light.temperature = {edge}")],
            MIGRATIONS,
        );

        assert_eq!(problems[1], vec![], "{edge}");
    }
}

// a location is two numbers in range, integers too; anything else keeps what was below
#[test]
fn a_location_is_latitude_and_longitude_in_range() {
    let berlin = Location {
        latitude: 52.52,
        longitude: 13.0,
    };
    let first = "[weather]\nlocation = [52.52, 13]\nplace = \" Berlin \"\nunits = \"imperial\"";
    let (config, problems) = layers(&[first], MIGRATIONS);

    assert_eq!(problems, [vec![]]);
    assert_eq!(config.location, Some(berlin));
    assert_eq!(config.place.as_deref(), Some("Berlin"));
    assert_eq!(config.units, Units::Imperial);

    for (bad, why) in [
        ("[91, 0]", "latitude 91 is outside -90 to 90"),
        ("[0, -180.5]", "longitude -180.5 is outside -180 to 180"),
        ("[nan, 0]", "latitude NaN is outside -90 to 90"),
        ("[52.52]", Location::EXPECTED),
        ("\"52.52, 13.41\"", Location::EXPECTED),
    ] {
        let (config, problems) = layers(&[first, &format!("weather.location = {bad}")], MIGRATIONS);

        assert_eq!(config.location, Some(berlin), "{bad}");
        assert_eq!(
            problems[1],
            said(&[(1, &format!("weather.location: {why}"))]),
            "{bad}"
        );
    }

    for bad in ["\"  \"", "\"a\\nb\""] {
        let (config, problems) = layers(&[first, &format!("weather.place = {bad}")], MIGRATIONS);

        assert_eq!(config.place.as_deref(), Some("Berlin"), "{bad}");
        assert_eq!(
            problems[1],
            said(&[(1, "weather.place: expected a line of text")])
        );
    }

    // as typed into Settings
    assert_eq!(
        Location::parse(" 48.85 ,2.35 "),
        Ok(toml::Value::Array(vec![
            toml::Value::Float(48.85),
            toml::Value::Float(2.35)
        ]))
    );
    assert!(Location::parse("52,52, 13,41").is_err());
    assert_eq!(
        Location::parse("-91, 0"),
        Err(String::from("latitude -91 is outside -90 to 90"))
    );
}

#[test]
fn a_table_key_given_a_value_says_so() {
    let (_, problems) = one("timings = 5\nclock = { a = 1 }\nmodules = true");

    assert_eq!(
        problems,
        said(&[
            (1, "timings: expected a table"),
            (2, "clock: expected \"24h\" or \"12h\""),
            (3, "modules: expected a table"),
        ])
    );
}

// TOML is all or nothing per file, so a broken one is skipped and the others still apply
#[test]
fn a_file_that_is_not_toml_is_skipped() {
    let broken = "[timings]\nexpand = 200\nhover = fast\n";

    let (config, problems) = layers(&["clock = \"12h\"", broken], MIGRATIONS);

    assert_eq!(config.clock, Hours::Twelve);
    assert_eq!(config.island.expand, Timings::default().expand);
    assert_eq!(problems[1].len(), 1);
    assert_eq!(problems[1][0].0, 3);
    assert!(
        problems[1][0]
            .1
            .starts_with("not valid TOML, skipped this file: ")
    );

    let (_, problems) = one("[modules]\nmedia = false\nmedia = true");
    assert_eq!(problems[0].0, 3);
}

/*
 * the last good config's paths are the files whose contents applied: one the read could not
 * take, and one TOML refuses whole, applied nothing, so neither is last good
 */
#[test]
fn a_file_that_did_not_apply_is_not_last_good() {
    use std::os::unix::fs::PermissionsExt;

    let dir = env::temp_dir().join(format!("kanade-config-applied-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let read = dir.join("a.toml");
    let broken = dir.join("b.toml");
    let unreadable = dir.join("c.toml");
    fs::write(&read, "clock = \"12h\"").unwrap();
    fs::write(&broken, "not TOML at all <<<").unwrap();
    fs::write(&unreadable, "clock = \"24h\"").unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();

    let mut problems = Vec::new();
    let (config, applied) = layers_at(
        &[read.clone(), broken, unreadable.clone()],
        Some("/home/you"),
        &mut problems,
    );

    assert_eq!(config.clock, Hours::Twelve);
    assert_eq!(applied, [read], "only the file that read applied");
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems[0].contains("not valid TOML, skipped this file: "),
        "{}",
        problems[0]
    );
    assert!(
        problems[1].contains(" unreadable, skipped: "),
        "{}",
        problems[1]
    );

    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_dir_all(&dir).unwrap();
}

// a fake history: version 1 called hover `peek`, version 2 kept timings under `motion`
#[test]
fn older_files_migrate_before_they_apply() {
    let migrations: &[Migration] = &[
        |table| {
            if let Some(Node::Table(timings)) = table.get_mut("timings").map(|e| &mut e.node)
                && let Some(peek) = timings.remove("peek")
            {
                timings.insert(String::from("hover"), peek);
            }
        },
        |table| {
            if let Some(motion) = table.remove("motion") {
                table.insert(String::from("timings"), motion);
            }
        },
    ];

    let v1 = "[timings]\npeek = 90";
    let v2 = "schema_version = 2\n[motion]\nexpand = 200\ncollapse = 0";
    let v3 = "schema_version = 3\n[timings]\ngrace = 300";

    let (config, problems) = layers(&[v1, v2, v3], migrations);

    assert_eq!(config.island.hover, ms(90));
    assert_eq!(config.island.expand, ms(200));
    assert_eq!(config.island.grace, ms(300));

    // a migrated key keeps the line it was written on
    assert_eq!(
        problems,
        [
            vec![],
            said(&[(4, "timings.collapse: 0 is outside 1-60000 ms")]),
            vec![],
        ]
    );
}

/*
 * a version this build cannot migrate from skips the file, so a newer build's settings.toml
 * never applies over the config below it after a downgrade
 */
#[test]
fn an_unusable_schema_version_skips_the_file() {
    let current = MIGRATIONS.len() + 1;
    let newer = format!("schema_version = {}\nclock = \"24h\"", current + 1);

    for (upper, problem) in [
        (
            newer.as_str(),
            format!(
                "schema_version {} is newer than this Kanade reads ({current}), skipped this file",
                current + 1
            ),
        ),
        (
            "clock = \"24h\"\nschema_version = \"two\"\ntimings.hover = 0",
            format!("schema_version: expected 1 to {current}, found \"two\", skipped this file"),
        ),
        (
            "schema_version = 0\nclock = \"24h\"",
            format!("schema_version: expected 1 to {current}, found 0, skipped this file"),
        ),
        (
            "schema_version = -1\nclock = \"24h\"",
            format!("schema_version: expected 1 to {current}, found -1, skipped this file"),
        ),
    ] {
        let (config, problems) = layers(&["clock = \"12h\"", upper], MIGRATIONS);
        let line = upper
            .lines()
            .position(|line| line.starts_with("schema"))
            .unwrap()
            + 1;

        assert_eq!(config.clock, Hours::Twelve, "{upper}");
        assert_eq!(problems, [vec![], vec![(line, problem)]]);
    }
}

// a valid v1 file with the key `timings.toast` dropped still applies, so live reload keeps working
#[test]
fn a_v1_toast_timing_migrates_away() {
    for text in [
        "schema_version = 1\n[timings]\ntoast = 5000\nhover = 100",
        "[timings]\ntoast = 5000\nhover = 100",
        "timings.toast = 5000\ntimings.hover = 100",
    ] {
        let (config, problems) = one(text);

        assert_eq!(problems, vec![], "{text}");
        assert_eq!(config.island.hover, ms(100), "{text}");
    }

    let (_, problems) = one("schema_version = 2\n[timings]\ntoast = 5000");
    assert_eq!(problems, said(&[(3, "unknown key timings.toast")]));
}

// `privacy.style` went with the dots: an older file with it applies without a complaint
#[test]
fn an_older_privacy_style_migrates_away() {
    for text in [
        "privacy.style = \"dots\"\nprivacy.indicators = false",
        "schema_version = 2\n[privacy]\nstyle = \"dots\"\nindicators = false",
    ] {
        let (config, problems) = one(text);

        assert_eq!(problems, vec![], "{text}");
        assert!(!config.privacy_indicators, "{text}");
    }

    let (_, problems) = one("schema_version = 3\nprivacy.style = \"dots\"");
    assert_eq!(problems, said(&[(2, "unknown key privacy.style")]));
}

#[test]
fn this_build_reads_its_own_version() {
    let (_, problems) = one(&format!("schema_version = {SCHEMA_VERSION}"));

    assert_eq!(problems, vec![]);
}

// every key a Module owns, once, and no two where one is a table of the other
#[test]
fn the_registry_names_each_setting_once() {
    let keys: Vec<&str> = settings().map(|setting| setting.key).collect();

    for (at, key) in keys.iter().enumerate() {
        for other in &keys[..at] {
            assert_ne!(key, other, "{key} twice");
            assert!(
                !key.starts_with(&format!("{other}.")) && !other.starts_with(&format!("{key}.")),
                "{key} and {other} overlap"
            );
        }

        assert!(
            !key.starts_with("modules.")
                && *key != "schema_version"
                && *key != "output"
                && !key.starts_with("output.")
        );
    }
}

#[test]
fn broken_links_and_disappearing_layers_report_reload_errors() {
    use std::os::unix::fs::symlink;

    let dir = env::temp_dir().join(format!("kanade-config-links-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let link = dir.join("theme.toml");
    let target = dir.join("theme");
    symlink(&target, &link).unwrap();
    let mut problems = Vec::new();
    assert!(!absent(&link));
    assert!(tomls(&dir, &mut problems).is_empty());
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("theme.toml"));

    problems.clear();
    fs::write(&target, "clock = '12h'").unwrap();
    let paths = tomls(&dir, &mut problems);
    let (config, applied) = layers_at(&paths, None, &mut problems);
    assert!(problems.is_empty());
    assert_eq!(config.clock, Hours::Twelve);
    assert_eq!(applied.as_slice(), std::slice::from_ref(&link));

    fs::remove_file(&link).unwrap();
    let (_, applied) = layers_at(&paths, None, &mut problems);
    assert!(applied.is_empty());
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("theme.toml"));
    problems.clear();
    assert!(absent(&link));
    assert!(tomls(&dir, &mut problems).is_empty());
    assert!(problems.is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_config_directory_reads_in_name_order() {
    let dir = env::temp_dir().join(format!("kanade-config-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);

    fs::create_dir_all(dir.join("nested.toml")).unwrap();
    for name in ["b.toml", "a.toml", "10.toml", ".hidden.toml", "notes.txt"] {
        fs::write(dir.join(name), "").unwrap();
    }

    let names: Vec<_> = tomls(&dir, &mut Vec::new())
        .iter()
        .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
        .collect();

    fs::remove_dir_all(&dir).unwrap();

    assert_eq!(names, ["10.toml", "a.toml", "b.toml"]);
    assert_eq!(tomls(&dir, &mut Vec::new()), Vec::<PathBuf>::new());
}

// without a home, `~` stays as written; a path that is not under `~/` is left alone
#[test]
fn only_a_leading_tilde_slash_is_home() {
    assert_eq!(expand("~/a.png", Some("/home/you/")), "/home/you/a.png");
    assert_eq!(expand("~/a.png", None), "~/a.png");
    assert_eq!(expand("/srv/~/a.png", Some("/home/you")), "/srv/~/a.png");
    assert_eq!(expand("~a.png", Some("/home/you")), "~a.png");
}

#[test]
fn the_environment_overrides_reduced_motion_both_ways() {
    assert_eq!(motion(None), None);
    assert_eq!(motion(Some(OsStr::new(""))), None);
    assert_eq!(motion(Some(OsStr::new("0"))), Some(Mode::Spring));
    assert_eq!(motion(Some(OsStr::new("1"))), Some(Mode::Reduced));
    assert_eq!(motion(Some(OsStr::new("yes"))), Some(Mode::Reduced));
}

#[test]
fn merge_tables_recursively_merges_subtables_and_overrides_scalars() {
    let mut target: toml::Table = r#"
            appearance = "dark"

            [island]
            autohide = false
            position = "top"
        "#
    .parse()
    .unwrap();

    let source: toml::Table = r#"
            [island]
            autohide = true
            size = 40

            [appearance]
            theme = "light"
        "#
    .parse()
    .unwrap();

    merge_tables(&mut target, source);

    assert_eq!(
        target.get("island").and_then(|v| v.get("autohide")),
        Some(&toml::Value::Boolean(true))
    );
    assert_eq!(
        target.get("island").and_then(|v| v.get("position")),
        Some(&toml::Value::String("top".to_owned()))
    );
    assert_eq!(
        target.get("island").and_then(|v| v.get("size")),
        Some(&toml::Value::Integer(40))
    );
    assert_eq!(
        target.get("appearance").and_then(|v| v.get("theme")),
        Some(&toml::Value::String("light".to_owned()))
    );
}
