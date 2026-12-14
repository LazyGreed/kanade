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
            sync(&root, Some((&scheme, tone))).unwrap();
            let roles = scheme.roles(tone);
            let gtk = render(GTK, roles).unwrap();
            let kitty = render(KITTY, &terminal_roles(&scheme, tone).unwrap()).unwrap();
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
fn foot_uses_kitty_ansi_without_hex_prefixes() {
    let scheme = scheme();
    let foot = foot_colors(&scheme, Tone::Light).unwrap();
    assert!(generated(&foot));
    assert_eq!(foot.matches(HEADER).count(), 1);
    let (_, palettes) = foot.split_once("[colors-dark]\n").unwrap();
    let (dark, light) = palettes.split_once("[colors-light]\n").unwrap();
    for (tone, palette) in [(Tone::Dark, dark), (Tone::Light, light)] {
        let kitty = render(KITTY, &terminal_roles(&scheme, tone).unwrap()).unwrap();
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
            assert!(kitty.contains(&format!("color{i} #{hex}\n")));
        }
    }
}

#[test]
fn sync_preserves_foreign_files_and_edits_and_restores_only_owned_exports() {
    let root = env::temp_dir().join(format!("kanade-apps-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let scheme = scheme();
    let apply = |tone| sync(&root, Some((&scheme, tone)));
    let browser = root.join("kanade/browser.css");
    let colors = root.join("luciole/colors.toml");
    let config = root.join("luciole/config.toml");
    let foot = root.join("foot/colors.ini");
    apply(Tone::Dark).unwrap();
    assert!(browser.exists() && !colors.exists() && !foot.exists());
    fs::create_dir(root.join("luciole")).unwrap();
    fs::create_dir(root.join("foot")).unwrap();
    fs::write(root.join("foot/foot.ini"), "include = colors.ini\n").unwrap();
    apply(Tone::Light).unwrap();
    assert!(!foot.exists());
    fs::write(
        root.join("foot/foot.ini"),
        format!("include = {}\n", foot.display()),
    )
    .unwrap();
    fs::write(&foot, "foreign").unwrap();
    assert!(apply(Tone::Light).is_err());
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
    apply(Tone::Dark).unwrap();
    let inodes = || [&browser, &config, &colors, &foot].map(|path| path.metadata().unwrap().ino());
    let before = inodes();
    apply(Tone::Dark).unwrap();
    assert_eq!(inodes(), before);
    let base = fs::read_to_string(&config).unwrap();
    let parsed = base.parse::<toml::Table>().unwrap();
    assert_eq!(
        parsed["browser"]["corner_radius_scale"].as_float(),
        Some(0.83)
    );
    sync(&root, None).unwrap();
    assert!(!config.exists() && !colors.exists() && !browser.exists() && !foot.exists());
    let mut rounded = scheme.clone();
    rounded.dark.insert("kanade_radius".into(), "12px".into());
    sync(&root, Some((&rounded, Tone::Dark))).unwrap();
    let original = fs::read_to_string(&config).unwrap();
    let edited = original.replace("corner_radius_scale = 1.0", "corner_radius_scale = 0.83");
    assert_ne!(original, edited);
    for text in [
        edited,
        format!("# {HEADER}\n[browser]\ncorner_radius_scale = 1.0\n"),
        format!("{base}# my change\n"),
        String::from("[browser]\n"),
    ] {
        fs::write(&config, &text).unwrap();
        apply(Tone::Light).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), text);
        sync(&root, None).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), text);
    }
    fs::write(&browser, "user css").unwrap();
    assert!(apply(Tone::Dark).is_err());
    assert!(foot.exists() && colors.exists());
    sync(&root, None).unwrap();
    assert_eq!(fs::read_to_string(&browser).unwrap(), "user css");
    fs::remove_dir_all(root).unwrap();
}
