use super::*;
use std::os::unix::fs::MetadataExt;

#[cfg(test)]
fn scheme() -> Scheme {
    let dark = super::super::tests::sample_roles();
    let mut light = dark.clone();
    light.insert("surface".into(), "#abcdef".into());
    light.insert("kanade_radius".into(), "0px".into());
    Scheme {
        wallpaper: PathBuf::new(),
        dark,
        light,
    }
}

#[test]
fn documented_overrides_load_and_select_app_themes() {
    use crate::config::{Config, apply_table, settings_table};

    let example = include_str!("../../../../../docs/wiki/App-Overrides.md")
        .split_once("```toml")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let table = settings_table(&format!("[appearance]\n{example}")).unwrap();
    let mut config = Config::default();
    let problems = apply_table(&mut config, &table);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(config.appearance.sync);

    let scheme = scheme();
    for tone in [Tone::Dark, Tone::Light] {
        let themes = Themes::new(&scheme, tone, &config.appearance.app_overrides);
        assert_eq!(themes.kitty, Some((&scheme, Tone::Dark)));
        assert_eq!(themes.foot, Some((&scheme, Tone::Light)));
        assert!(themes.luciole.is_none());
        assert_eq!(themes.browser, Some((&scheme, tone)));
        assert_eq!(themes.niri, themes.browser);
        assert_eq!(themes.umbriel, themes.browser);
        assert_eq!(themes.obs, themes.browser);
    }
}

#[test]
fn adapter_ignores_malformed_entries_when_called_without_validation() {
    let scheme = scheme();
    let themes = Themes::new(
        &scheme,
        Tone::Light,
        "kitty = dark,kitty=invalid,../foot=off,browser=off,foot=dark,foot=inherit,luciole=dark=off,niri,umbriel=off,obs=dark",
    );
    assert_eq!(themes.kitty, Some((&scheme, Tone::Dark)));
    assert_eq!(themes.foot, Some((&scheme, Tone::Light)));
    assert_eq!(themes.luciole, themes.foot);
    assert_eq!(themes.niri, themes.foot);
    assert_eq!(themes.obs, Some((&scheme, Tone::Dark)));
    assert!(themes.browser.is_none() && themes.umbriel.is_none());
}

#[test]
fn kitty_sync_and_restore_preserve_explicit_dim_opacity() {
    let root = env::temp_dir().join(format!("kanade-kitty-dim-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let config = root.join("kitty.conf");
    let original = "font_size 14\ndim_opacity 0.73\n";
    fs::write(&config, original).unwrap();
    for tone in [Tone::Dark, Tone::Light] {
        apply_kitty(&root, &scheme(), tone).unwrap();
        assert_eq!(
            fs::read_to_string(&config).unwrap(),
            format!("{original}{KITTY_INCLUDE}\n")
        );
        let colors = fs::read_to_string(root.join("kanade.conf")).unwrap();
        assert!(
            !colors
                .lines()
                .any(|line| line.split_whitespace().next() == Some("dim_opacity"))
        );
    }
    restore_kitty(&root).unwrap();
    assert_eq!(fs::read_to_string(&config).unwrap(), original);
    assert!(!root.join("kanade.conf").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn kitty_light_mode_sets_fg_override_unless_explicitly_configured() {
    let root = env::temp_dir().join(format!("kanade-kitty-fg-override-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir(&root).unwrap();
    let config = root.join("kitty.conf");

    // Commented-out option does not count as explicit configuration.
    fs::write(&config, "font_size 14\n# text_fg_override_threshold 0\n").unwrap();
    apply_kitty(&root, &scheme(), Tone::Light).unwrap();
    let light = fs::read_to_string(root.join("kanade.conf")).unwrap();
    assert!(light.contains("text_fg_override_threshold 4.5 ratio\n"));

    // Dark mode omits the override so kitty resets to its default (or user value).
    apply_kitty(&root, &scheme(), Tone::Dark).unwrap();
    let dark = fs::read_to_string(root.join("kanade.conf")).unwrap();
    assert!(!dark.contains("text_fg_override_threshold"));

    // Explicit user setting in kitty.conf is respected in light mode.
    fs::write(&config, "font_size 14\ntext_fg_override_threshold 0\n").unwrap();
    apply_kitty(&root, &scheme(), Tone::Light).unwrap();
    let overridden = fs::read_to_string(root.join("kanade.conf")).unwrap();
    assert!(!overridden.contains("text_fg_override_threshold"));

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn changing_overrides_reselects_palettes_and_restores_only_owned_files() {
    let root = env::temp_dir().join(format!("kanade-app-overrides-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    for dir in ["kitty", "foot", "luciole", "niri", "umbriel", "obs-studio"] {
        fs::create_dir(root.join(dir)).unwrap();
    }
    let kitty = root.join("kitty/kitty.conf");
    fs::write(&kitty, KITTY_INCLUDE).unwrap();
    fs::write(root.join("kitty/kanade.conf"), "user colors").unwrap();
    let foot = root.join("foot/colors.ini");
    fs::write(
        root.join("foot/foot.ini"),
        format!("include={}\n", foot.display()),
    )
    .unwrap();
    let niri = root.join("niri/config.kdl");
    fs::write(&niri, "layout {}\n").unwrap();
    fs::write(root.join("umbriel/config.toml"), "[general]\n").unwrap();
    let obs_ini = root.join("obs-studio/user.ini");
    fs::write(&obs_ini, "[Appearance]\nTheme=com.obsproject.Yami.Light\n").unwrap();
    let obs_theme = root.join("obs-studio/themes/Kanade.ovt");
    let luciole = root.join("luciole/colors.toml");
    let browser_css = root.join("kanade/browser.css");
    let mut scheme = scheme();
    scheme.light.insert("primary".into(), "#abcdef".into());
    let mut state = SyncState::default();
    let mut apply = |overrides| {
        sync(
            &root,
            Themes::new(&scheme, Tone::Dark, overrides),
            &mut state,
            |_| Ok(()),
        )
        .unwrap()
    };
    apply("kitty=off,foot=light,luciole=off,niri=light,browser=light,umbriel=light,obs=light");
    assert_eq!(fs::read_to_string(&kitty).unwrap(), KITTY_INCLUDE);
    assert_eq!(
        fs::read_to_string(&foot).unwrap(),
        foot_colors(&scheme, Tone::Light).unwrap()
    );
    assert_eq!(
        fs::read_to_string(&browser_css).unwrap(),
        browser(&scheme, Tone::Light).unwrap()
    );
    assert!(!luciole.exists());
    for file in ["niri/kanade.kdl", "umbriel/kanade.toml"] {
        assert!(
            fs::read_to_string(root.join(file))
                .unwrap()
                .contains("#abcdef")
        );
    }
    assert!(
        fs::read_to_string(&obs_theme)
            .unwrap()
            .contains("dark: 'false';")
    );
    assert_eq!(
        ini_value(&fs::read_to_string(&obs_ini).unwrap(), "Appearance", "Theme").as_deref(),
        Some(OBS_THEME_ID)
    );
    apply("kitty=off,foot=off,luciole=light,niri=off,umbriel=off,obs=dark");
    assert!(
        fs::read_to_string(&obs_theme)
            .unwrap()
            .contains("dark: 'true';")
    );
    apply("kitty=off,foot=off,luciole=light,niri=off,umbriel=off,obs=off");
    assert!(!foot.exists() && !root.join("umbriel/kanade.toml").exists() && !obs_theme.exists());
    assert_eq!(
        ini_value(&fs::read_to_string(&obs_ini).unwrap(), "Appearance", "Theme").as_deref(),
        Some("com.obsproject.Yami.Light")
    );
    assert_eq!(fs::read_to_string(niri).unwrap(), "layout {}\n");
    assert_eq!(
        fs::read_to_string(&luciole).unwrap(),
        luciole_colors(&scheme, Tone::Light).unwrap()
    );
    assert_eq!(
        fs::read_to_string(&browser_css).unwrap(),
        browser(&scheme, Tone::Dark).unwrap()
    );
    apply("kitty=off,foot=off,luciole=off,niri=off,umbriel=off,obs=inherit");
    assert!(obs_theme.exists());
    sync(&root, Themes::default(), &mut state, |_| Ok(())).unwrap();
    assert!(!browser_css.exists() && !luciole.exists() && !obs_theme.exists());
    assert_eq!(fs::read_to_string(kitty).unwrap(), KITTY_INCLUDE);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn cold_start_exports_the_same_finish_to_apps_in_both_tones() {
    use super::super::super::finish;
    use crate::look::Finish;

    let root = env::temp_dir().join(format!("kanade-finish-{}", std::process::id()));
    fs::create_dir_all(root.join("foot")).unwrap();
    fs::create_dir_all(root.join("luciole")).unwrap();
    fs::write(
        root.join("foot/foot.ini"),
        format!("include={}\n", root.join("foot/colors.ini").display()),
    )
    .unwrap();
    let mut appearance = crate::config::Appearance::default();
    for finish in [Finish::Mono, Finish::Paper, Finish::Blur] {
        appearance.finish = finish;
        let scheme = finish::scheme(&appearance, None, None);
        for tone in [Tone::Dark, Tone::Light] {
            let mut state = SyncState::default();
            sync(&root, Themes::new(&scheme, tone, ""), &mut state, |_| Ok(())).unwrap();
            let roles = scheme.roles(tone);
            let gtk = render(GTK, roles).unwrap();
            let kitty = render(KITTY, &kitty_roles(&scheme, tone)).unwrap();
            let qt = render(QT, roles).unwrap();
            let browser = fs::read_to_string(root.join("kanade/browser.css")).unwrap();
            let selected = browser.split_once("prefers-color-scheme:").unwrap().0;
            let foot = fs::read_to_string(root.join("foot/colors.ini")).unwrap();
            let luciole = fs::read_to_string(root.join("luciole/colors.toml"))
                .unwrap()
                .parse::<toml::Table>()
                .unwrap();
            for &role in LUCIOLE {
                assert_eq!(luciole["colors"][role].as_str(), Some(roles[role].as_str()));
            }
            let surface = &roles["surface"];
            let primary = &roles["primary"];
            let ink = &roles["on_primary"];
            let radius = &roles["kanade_radius"];
            assert!(gtk.contains(&format!("window_bg_color {surface};")));
            assert!(gtk.contains(&format!("accent_bg_color {primary};")));
            assert!(gtk.contains(&format!("accent_fg_color {ink};")));
            assert!(gtk.contains(&format!("border-radius: {radius};")));
            assert!(selected.contains(&format!("--kanade-window: {surface};")));
            assert!(selected.contains(&format!("--kanade-focus: {primary};")));
            assert!(selected.contains(&format!("--kanade-radius: {radius};")));
            assert!(kitty.contains(&format!("background {surface}\n")));
            assert!(kitty.contains(&format!("active_tab_background {primary}\n")));
            assert!(kitty.contains(&format!("active_tab_foreground {ink}\n")));
            assert!(foot.contains(&format!("[main]\ninitial-color-theme={}\n", tone.name())));
            assert!(foot.contains(&format!(
                "[colors-{}]\nforeground={}\nbackground={}\n",
                tone.name(),
                &roles["on_surface"][1..],
                &surface[1..]
            )));
            assert!(qt.contains(&format!(
                ", {surface}, {}, {primary}, {ink},",
                roles["shadow"]
            )));
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn paper_exports_readable_links_without_recoloring_selection_or_borders() {
    use super::super::super::finish;
    use crate::appearance::matugen::hex;
    use crate::theme::contrast;

    let mut appearance = crate::config::Appearance::default();
    appearance.finish = crate::look::Finish::Paper;
    let scheme = finish::scheme(&appearance, None, None);
    let roles = &scheme.light;
    let link = &roles["primary_text"];
    let fill = &roles["primary"];
    assert_ne!(link, fill);
    let gtk = render(GTK, roles).unwrap();
    assert!(gtk.contains(&format!("accent_color {link};")));
    assert!(gtk.contains(&format!("accent_bg_color {fill};")));
    let qt = render(QT, roles).unwrap();
    for state in ["active", "inactive", "disabled"] {
        let prefix = format!("{state}_colors=");
        let palette = qt
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .unwrap();
        let colors: Vec<_> = palette.split(", ").map(|c| hex(c).unwrap()).collect();
        for (fg, bg) in [(0, 10), (6, 9), (8, 1), (13, 12), (14, 16), (19, 18)] {
            assert!(contrast(colors[fg], colors[bg]) >= 4.5);
        }
    }
    let kde = render(KDE, roles).unwrap();
    assert!(kde.contains(&format!("ForegroundLink={link}\n")));
    let browser = browser(&scheme, Tone::Light).unwrap();
    let selected = browser.split_once("prefers-color-scheme:").unwrap().0;
    for (name, role) in [
        ("hover", "surface_container_highest"),
        ("text", "on_surface"),
        ("selected-text", "on_secondary_container"),
        ("selection", "secondary_container"),
    ] {
        assert!(selected.contains(&format!("--kanade-{name}: {};", roles[role])));
    }
    let kitty = render(KITTY, &kitty_roles(&scheme, Tone::Light)).unwrap();
    assert!(kitty.contains("color7 #5f6165\n"));
    assert!(kitty.contains(&format!(
        "inactive_border_color {}\n",
        roles["outline_variant"]
    )));
    let foot = foot_colors(&scheme, Tone::Light).unwrap();
    let light = foot.split_once("[colors-light]\n").unwrap().1;
    let white = light
        .lines()
        .find_map(|line| line.strip_prefix("regular7="))
        .unwrap();
    assert!(
        contrast(
            hex(&format!("#{white}")).unwrap(),
            hex(&roles["surface"]).unwrap()
        ) >= 4.5
    );
}

#[test]
fn browser_defaults_to_selected_tone_and_scopes_overrides_to_chrome() {
    let mut scheme = scheme();
    scheme
        .dark
        .insert("kanade_radius".into(), "5px; color:red".into());
    let css = browser(&scheme, Tone::Dark).unwrap();
    assert!(generated(&css));
    assert!(css.contains("chrome://browser/content/browser.xhtml"));
    assert!(css.contains("kanade.follow-system-theme"));
    assert!(!css.contains("{{") && !css.contains("color:red"));
    let (selected, alternate) = css.split_once("prefers-color-scheme: light").unwrap();
    assert!(selected.contains("--kanade-window: #123456"));
    assert!(selected.contains("--kanade-radius: 10px"));
    assert!(alternate.contains("--kanade-window: #abcdef"));
    assert!(alternate.contains("--kanade-radius: 0px"));
    assert!(
        render(GTK, &scheme.dark)
            .unwrap()
            .contains("border-radius: 10px")
    );
}

#[test]
fn foot_matches_kitty_ansi_except_for_light_color7() {
    let scheme = scheme();
    let outline = &scheme.light["outline_variant"];
    let foot = foot_colors(&scheme, Tone::Light).unwrap();
    assert!(generated(&foot));
    assert_eq!(foot.matches(HEADER).count(), 1);
    let (_, palettes) = foot.split_once("[colors-dark]\n").unwrap();
    let (dark, light) = palettes.split_once("[colors-light]\n").unwrap();
    for (tone, palette) in [(Tone::Dark, dark), (Tone::Light, light)] {
        let kitty = render(KITTY, &kitty_roles(&scheme, tone)).unwrap();
        let colors: BTreeMap<_, _> = palette
            .lines()
            .map(|line| line.split_once('=').unwrap())
            .collect();
        assert_eq!(colors.len(), 20);
        for value in colors.values() {
            assert_eq!(value.len(), 6);
            assert!(u32::from_str_radix(value, 16).is_ok());
        }
        for i in 0..16 {
            let group = if i < 8 { "regular" } else { "bright" };
            let hex = colors[format!("{group}{}", i % 8).as_str()];
            if tone == Tone::Light && i == 7 {
                assert_eq!(hex, &outline[1..]);
                assert!(kitty.contains(&format!("inactive_border_color {outline}\n")));
                assert!(kitty.contains("color7 #5f6165\n"));
            } else {
                assert!(kitty.contains(&format!("color{i} #{hex}\n")));
            }
        }
    }
}

#[test]
fn foot_include_respects_sections_comments_and_paths() {
    use std::os::unix::fs::symlink;

    let pid = std::process::id();
    let mut attempt = 0;
    let root = loop {
        let root = env::temp_dir().join(format!("kanade-foot-{pid}-{attempt}"));
        match fs::create_dir(&root) {
            Ok(()) => break root,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
            Err(err) => panic!("cannot create {}: {err}", root.display()),
        }
    };
    let dir = root.join("foot");
    fs::create_dir(&dir).unwrap();
    let config = dir.join("foot.ini");
    let colors = dir.join("colors.ini");
    let included = || foot_included(&root, &colors).unwrap();
    assert!(!included());
    let path = colors.display();
    for text in [
        format!("# include={path}"),
        format!("[main]\n[colors-dark]\ninclude={path}"),
        format!("include={path}.bak # unrelated"),
        format!("include={path}/."),
        "include=colors.ini".into(),
    ] {
        fs::write(&config, &text).unwrap();
        assert!(!included(), "{text}");
    }
    for text in [
        format!("include = {path} # palette"),
        format!("[colors-dark]\n[main] # reopened\ninclude={path}"),
        format!("include={}/../foot/./colors.ini", dir.display()),
    ] {
        fs::write(&config, &text).unwrap();
        assert!(included(), "{text}");
    }
    if let Some(home) = super::super::super::home_dir() {
        fs::write(
            &config,
            "[main]\ninclude=~/.config/./foot/colors.ini # palette",
        )
        .unwrap();
        assert!(foot_included(&root, &home.join(".config/foot/colors.ini")).unwrap());
    }
    fs::create_dir_all(root.join("elsewhere/sub")).unwrap();
    symlink(root.join("elsewhere/sub"), dir.join("link")).unwrap();
    fs::write(
        &config,
        format!("include={}/link/../colors.ini", dir.display()),
    )
    .unwrap();
    assert!(!included());
    assert!(!colors.exists());
    fs::remove_file(&config).unwrap();
    symlink(&colors, &config).unwrap();
    assert!(foot_included(&root, &colors).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn sync_preserves_foreign_files_and_edits_and_restores_only_owned_exports() {
    let root = env::temp_dir().join(format!("kanade-apps-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let scheme = scheme();
    let mut state = SyncState::default();
    let apply = |tone, state: &mut SyncState| {
        sync(&root, Themes::new(&scheme, tone, ""), state, |_| Ok(()))
    };
    let browser = root.join("kanade/browser.css");
    let colors = root.join("luciole/colors.toml");
    let config = root.join("luciole/config.toml");
    let foot = root.join("foot/colors.ini");
    apply(Tone::Dark, &mut state).unwrap();
    assert!(browser.exists() && !colors.exists() && !foot.exists());
    fs::create_dir(root.join("luciole")).unwrap();
    fs::create_dir(root.join("foot")).unwrap();
    fs::write(root.join("foot/foot.ini"), "include = colors.ini\n").unwrap();
    apply(Tone::Light, &mut state).unwrap();
    assert!(!foot.exists());
    fs::write(
        root.join("foot/foot.ini"),
        format!("include = {}\n", foot.display()),
    )
    .unwrap();
    fs::write(&foot, "foreign").unwrap();
    assert!(apply(Tone::Light, &mut state).is_err());
    assert_eq!(fs::read_to_string(&foot).unwrap(), "foreign");
    let palette = fs::read_to_string(&colors)
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    assert_eq!(palette.len(), 3);
    assert_eq!(palette["colors"], palette["light"]);
    assert_eq!(palette["dark"].as_table().unwrap().len(), 28);
    assert_eq!(palette["dark"]["surface"].as_str(), Some("#123456"));
    assert_eq!(palette["light"]["surface"].as_str(), Some("#abcdef"));
    assert!(fs::read_to_string(&config).unwrap().contains("scale = 0.0"));
    fs::remove_file(&foot).unwrap();
    apply(Tone::Dark, &mut state).unwrap();
    let inodes = || [&browser, &config, &colors, &foot].map(|path| path.metadata().unwrap().ino());
    let before = inodes();
    apply(Tone::Dark, &mut state).unwrap();
    assert_eq!(inodes(), before);
    let base = fs::read_to_string(&config).unwrap();
    let parsed = base.parse::<toml::Table>().unwrap();
    assert_eq!(parsed["browser"]["color_scheme"].as_str(), Some("auto"));
    assert_eq!(
        parsed["browser"]["corner_radius_scale"].as_float(),
        Some(0.83)
    );
    sync(&root, Themes::default(), &mut state, |_| Ok(())).unwrap();
    assert!(!config.exists() && !colors.exists() && !browser.exists() && !foot.exists());
    // Legacy generated config (without color_scheme) is upgraded on sync and removed on disable.
    fs::write(
        &config,
        format!("# {HEADER} (generated scale 0.83)\n[browser]\ncorner_radius_scale = 0.83\n"),
    )
    .unwrap();
    apply(Tone::Dark, &mut state).unwrap();
    assert_eq!(fs::read_to_string(&config).unwrap(), base);
    sync(&root, Themes::default(), &mut state, |_| Ok(())).unwrap();
    assert!(!config.exists());
    let mut rounded = scheme.clone();
    rounded.dark.insert("kanade_radius".into(), "12px".into());
    sync(
        &root,
        Themes::new(&rounded, Tone::Dark, ""),
        &mut state,
        |_| Ok(()),
    )
    .unwrap();
    let original = fs::read_to_string(&config).unwrap();
    let edited = original.replace("corner_radius_scale = 1.0", "corner_radius_scale = 0.83");
    let edited_scheme = original.replace("color_scheme = \"auto\"", "color_scheme = \"dark\"");
    assert_ne!(original, edited);
    assert_ne!(original, edited_scheme);
    for text in [
        edited,
        edited_scheme,
        format!("# {HEADER}\n[browser]\ncolor_scheme = \"auto\"\ncorner_radius_scale = 1.0\n"),
        format!("{base}# my change\n"),
        String::from("[browser]\n"),
    ] {
        fs::write(&config, &text).unwrap();
        apply(Tone::Light, &mut state).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), text);
        sync(&root, Themes::default(), &mut state, |_| Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), text);
    }
    fs::write(&browser, "user css").unwrap();
    assert!(apply(Tone::Dark, &mut state).is_err());
    assert!(foot.exists() && colors.exists());
    sync(&root, Themes::default(), &mut state, |_| Ok(())).unwrap();
    assert_eq!(fs::read_to_string(&browser).unwrap(), "user css");
    fs::remove_dir_all(root).unwrap();
}
