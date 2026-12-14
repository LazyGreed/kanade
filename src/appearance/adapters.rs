//! Opt-in desktop appearance adapters. Each target has its own file or preference contract.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::Builder;
use std::time::{Duration, Instant};

use super::child::{self, Interrupt, Ran};
use super::matugen::Generation;
use crate::atomic::{self, Mode};
use crate::config::{Appearance, Config};
use crate::look::Tone;

mod colors;
mod desktop;
mod finish;
mod icons;
mod ini;
mod portal;
mod qt;
mod state;
mod worker;
mod zen;

pub(crate) use state::{home_dir, state_dir};
pub(super) use worker::colors;
pub use worker::sync;
#[cfg(test)]
use worker::*;

use desktop::*;
use icons::IconThemes;
use ini::*;
use qt::*;
use state::*;
use zen::*;

pub use colors::Scheme;

const HELPER_TIMEOUT: Duration = Duration::from_secs(2);
const ZEN_BEGIN: &str = "// Kanade appearance sync: begin";
const ZEN_END: &str = "// Kanade appearance sync: end";
const ZEN_PREFIX_NEWLINE: &str = "// Kanade appearance sync: prefix ended with newline";
const ZEN_PREFIX_NO_NEWLINE: &str = "// Kanade appearance sync: prefix had no final newline";
// the toolbar follows the system, which Zen reads live from the desktop portal
const ZEN_PREFS: [(&str, &str); 1] = [("browser.theme.toolbar-theme", "2")];
// once written by Kanade, they kept Zen from following the portal; restored when Zen is closed
const ZEN_RETIRED: [&str; 1] = ["ui.systemUsesDarkTheme"];
const HELPER_RETRY: Duration = Duration::from_secs(2);
const INTERFACE_SCHEMA: &str = "org.gnome.desktop.interface";

pub const FONT_NAME: &str = "JetBrainsMono Nerd Font 11";
pub const CURSOR_DARK: &str = "Bibata-Modern-Classic";
pub const CURSOR_LIGHT: &str = "Bibata-Modern-Ice";
pub const ICON_DARK: &str = "Papirus-Dark";
pub const ICON_LIGHT: &str = "Papirus";
pub const GTK_THEME_DARK: &str = "adw-gtk3-dark";
pub const GTK_THEME_LIGHT: &str = "adw-gtk3";

#[derive(Clone, Debug, PartialEq)]
enum Request {
    Set(Box<Appearance>),
    Disable,
    Colors(Box<Generation>),
}

type Helper<T> = Ran<Request, T>;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::thread;
    use std::time::Instant;

    use super::*;

    static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let root = env::temp_dir().join(format!(
            "kanade-{name}-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    // the settings file of one GTK dir under a temp config root, its parent made
    fn gtk_settings_path(root: &Path, which: GtkConfig) -> PathBuf {
        let dir = root.join(which.dir());
        fs::create_dir_all(&dir).unwrap();
        dir.join("settings.ini")
    }

    const GTK_THEMES: [&str; 2] = ["adw-gtk3", "adw-gtk3-dark"];

    #[test]
    fn installed_icon_and_cursor_choices_are_independent_of_tone() {
        let root = temp_dir("icons");
        let mut appearance = Appearance::default();
        let resolve = |a: &Appearance| IconThemes::from_roots(a, [root.clone()]);
        assert!(resolve(&appearance).icon.is_none());
        assert!(resolve(&appearance).cursor.is_none());
        for name in [ICON_LIGHT, ICON_DARK, "My Icons", "bad\nname"] {
            fs::create_dir(root.join(name)).unwrap();
            fs::write(root.join(name).join("index.theme"), "[Icon Theme]\n").unwrap();
        }
        for name in [CURSOR_DARK, CURSOR_LIGHT, "My Cursor"] {
            fs::create_dir_all(root.join(name).join("cursors")).unwrap();
        }
        for (tone, icon, cursor) in [
            (Tone::Light, ICON_LIGHT, CURSOR_LIGHT),
            (Tone::Dark, ICON_DARK, CURSOR_DARK),
        ] {
            appearance.tone = tone;
            appearance.icon_theme = Some("  ".into());
            appearance.cursor_theme = None;
            let auto = resolve(&appearance);
            assert_eq!(auto.icon.as_deref(), Some(icon));
            assert_eq!(auto.cursor.as_deref(), Some(cursor));
            appearance.icon_theme = Some("My Icons".into());
            appearance.cursor_theme = Some("My Cursor".into());
            let pinned = resolve(&appearance);
            assert_eq!(pinned.icon, appearance.icon_theme);
            assert_eq!(pinned.cursor, appearance.cursor_theme);
        }
        for invalid in [
            "../My Icons",
            "/My Icons",
            "My Cursor",
            "missing",
            "bad\nname",
        ] {
            appearance.icon_theme = Some(invalid.into());
            let found = resolve(&appearance);
            assert!(found.icon.is_none());
            assert_eq!(found.cursor, appearance.cursor_theme);
        }
        appearance.cursor_theme = Some("My Icons".into());
        assert!(resolve(&appearance).cursor.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn gtk_skips_unavailable_choices_and_restores_only_owned_keys() {
        let root = temp_dir("gtk-icons");
        for which in GtkConfig::ALL {
            let path = gtk_settings_path(&root, which);
            fs::write(
                &path,
                "[Settings]\ngtk-icon-theme-name=Before\ngtk-cursor-theme-name=Original\n",
            )
            .unwrap();
            let mut state = SyncState::default();
            let mut icons = IconThemes {
                icon: Some("Selected".into()),
                cursor: None,
            };
            let apply = |icons: &IconThemes, state: &mut SyncState| {
                let settings = GtkSettings {
                    tone: Tone::Dark,
                    desktop_theme: None,
                    themes: &[],
                    icons,
                };
                apply_gtk_config_with_save(which, &path, &settings, state, |_| Ok(())).unwrap();
            };
            apply(&icons, &mut state);
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.contains("gtk-icon-theme-name=Selected\n"));
            assert!(text.contains("gtk-cursor-theme-name=Original\n"));
            assert!(which.saved(&state).unwrap().cursor_theme.is_none());
            icons.icon = None;
            icons.cursor = Some("Pointer".into());
            apply(&icons, &mut state);
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.contains("gtk-icon-theme-name=Selected\n"));
            assert!(text.contains("gtk-cursor-theme-name=Pointer\n"));
            fs::write(&path, text.replace("Pointer", "Manual")).unwrap();
            restore_gtk_config_with_save(which, &path, &mut state, |_| Ok(())).unwrap();
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                "[Settings]\ngtk-icon-theme-name=Before\ngtk-cursor-theme-name=Manual\n"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn maps_tone_to_the_desktop_preference() {
        assert_eq!(preference(Tone::Dark), "prefer-dark");
        assert_eq!(preference(Tone::Light), "prefer-light");
    }

    #[test]
    fn maps_tone_to_the_gtk3_dark_preference() {
        assert_eq!(gtk_dark_preference(Tone::Dark), "1");
        assert_eq!(gtk_dark_preference(Tone::Light), "0");
    }

    #[test]
    fn parses_gsettings_strings_without_shell_quoting() {
        assert_eq!(
            parse_gsettings_string(b"'adw-gtk3-dark'\n"),
            Some(String::from("adw-gtk3-dark"))
        );
        assert_eq!(parse_gsettings_string(b"prefer-dark\n"), None);
    }

    #[test]
    fn chooses_the_installed_gtk_theme_pair_for_each_tone() {
        let themes = [String::from("adw-gtk3"), String::from("adw-gtk3-dark")];
        assert_eq!(
            paired_theme("adw-gtk3", Tone::Dark, &themes),
            Some(String::from("adw-gtk3-dark"))
        );
        assert_eq!(
            paired_theme("adw-gtk3-dark", Tone::Light, &themes),
            Some(String::from("adw-gtk3"))
        );
        assert_eq!(
            paired_theme("adw-gtk3", Tone::Light, &themes),
            Some(String::from("adw-gtk3"))
        );
        assert_eq!(paired_theme("unknown", Tone::Dark, &themes), None);
    }

    #[test]
    fn gtk_theme_pair_supports_adwaita_dark_suffix_casing() {
        let themes = [String::from("Adwaita"), String::from("Adwaita-dark")];
        assert_eq!(
            paired_theme("Adwaita-dark", Tone::Light, &themes),
            Some(String::from("Adwaita"))
        );
        assert_eq!(
            paired_theme("Adwaita", Tone::Dark, &themes),
            Some(String::from("Adwaita-dark"))
        );
    }

    #[test]
    fn qt_styles_that_ignore_the_palette_give_way_to_one_that_draws_it() {
        assert_eq!(
            qt_style_for_tone("kvantum-dark", Tone::Light, None),
            "Fusion"
        );
        assert_eq!(
            qt_style_for_tone("kvantum-dark", Tone::Dark, None),
            "kvantum-dark"
        );
        assert_eq!(qt_style_for_tone("Darkly", Tone::Light, None), "Fusion");
        assert_eq!(qt_style_for_tone("Fusion", Tone::Light, None), "Fusion");

        for tone in [Tone::Dark, Tone::Light] {
            assert_eq!(
                qt_style_for_tone("kvantum-dark", tone, Some("Darkly")),
                "Darkly"
            );
            assert_eq!(qt_style_for_tone("kvantum", tone, Some("Fusion")), "Fusion");
            assert_eq!(qt_style_for_tone("Darkly", tone, Some("Darkly")), "Darkly");
            assert_eq!(qt_style_for_tone("Breeze", tone, Some("Darkly")), "Breeze");
        }
    }

    #[test]
    fn updates_only_the_requested_qt_ini_keys_and_restores_original_values() {
        let original = "[Appearance]\nstyle=kvantum-dark\ncustom_palette=false\nicon_theme=Papirus\n\n[SettingsWindow]\ngeometry=x\n";
        let mut updated = ini_set(
            original,
            "Appearance",
            "color_scheme_path",
            "/tmp/simple.conf",
        );
        updated = ini_set(&updated, "Appearance", "custom_palette", "true");
        updated = ini_set(&updated, "Appearance", "style", "Fusion");
        let font_target = "\"JetBrainsMono Nerd Font,11,-1,5,50,0,0,0,0,0\"";
        updated = ini_set(&updated, "General", "font", font_target);
        assert!(updated.contains("color_scheme_path=/tmp/simple.conf"));
        assert!(updated.contains("style=Fusion"));
        assert!(updated.contains("icon_theme=Papirus"));
        assert!(updated.contains("font=\"JetBrainsMono Nerd Font,11,-1,5,50,0,0,0,0,0\""));
        assert!(updated.contains("[SettingsWindow]\ngeometry=x"));

        let mut restored = updated.clone();
        restore_ini_value(
            &mut restored,
            "Appearance",
            "color_scheme_path",
            &SavedValue {
                before: None,
                applied: String::from("/tmp/simple.conf"),
                pending: None,
            },
        );
        restore_ini_value(
            &mut restored,
            "Appearance",
            "custom_palette",
            &SavedValue {
                before: Some(String::from("false")),
                applied: String::from("true"),
                pending: None,
            },
        );
        restore_ini_value(
            &mut restored,
            "Appearance",
            "style",
            &SavedValue {
                before: Some(String::from("kvantum-dark")),
                applied: String::from("Fusion"),
                pending: None,
            },
        );
        restore_ini_value(
            &mut restored,
            "General",
            "font",
            &SavedValue {
                before: None,
                applied: font_target.to_owned(),
                pending: None,
            },
        );
        assert_eq!(
            ini_value(&restored, "Appearance", "color_scheme_path"),
            None
        );
        assert_eq!(
            ini_value(&restored, "Appearance", "custom_palette"),
            Some(String::from("false"))
        );
        assert_eq!(ini_value(&restored, "General", "font"), None);
        assert!(restored.contains("style=kvantum-dark"));
    }

    #[test]
    fn gtk3_theme_and_dark_preference_restore_without_touching_other_settings() {
        let original = "[Settings]\ngtk-theme-name=adw-gtk3-dark\ngtk-application-prefer-dark-theme=1\ngtk-font-name=Inter 11\n";
        let light = gtk_ini_set(
            &gtk_ini_set(original, "Settings", "gtk-theme-name", "adw-gtk3"),
            "Settings",
            "gtk-application-prefer-dark-theme",
            "0",
        );
        assert_eq!(
            gtk_ini_value(&light, "Settings", "gtk-theme-name").as_deref(),
            Some("adw-gtk3")
        );
        assert_eq!(
            gtk_ini_value(&light, "Settings", "gtk-application-prefer-dark-theme").as_deref(),
            Some("0")
        );

        let mut restored = light;
        restore_gtk_ini_value(
            &mut restored,
            "Settings",
            "gtk-theme-name",
            &SavedValue {
                before: Some(String::from("adw-gtk3-dark")),
                applied: String::from("adw-gtk3"),
                pending: None,
            },
        );
        restore_gtk_ini_value(
            &mut restored,
            "Settings",
            "gtk-application-prefer-dark-theme",
            &SavedValue {
                before: Some(String::from("1")),
                applied: String::from("0"),
                pending: None,
            },
        );
        assert_eq!(restored, original);
    }

    #[test]
    fn gtk_theme_and_dark_preference_apply_in_light_and_dark_for_both_dirs() {
        let themes = GTK_THEMES.map(String::from);
        for which in GtkConfig::ALL {
            let root = temp_dir("gtk-apply");
            let path = gtk_settings_path(&root, which);
            let original = "[Settings]\ngtk-theme-name=adw-gtk3-dark\ngtk-application-prefer-dark-theme=1\ngtk-font-name=Inter 11\n";
            fs::write(&path, original).unwrap();
            let mut state = SyncState::default();

            apply_gtk_config_with_save(
                which,
                &path,
                &GtkSettings {
                    tone: Tone::Light,
                    desktop_theme: Some("adw-gtk3-dark"),
                    themes: &themes,
                    icons: &IconThemes::default(),
                },
                &mut state,
                |_| Ok(()),
            )
            .unwrap();
            let light = fs::read_to_string(&path).unwrap();
            assert_eq!(
                gtk_ini_value(&light, "Settings", "gtk-theme-name").as_deref(),
                Some("adw-gtk3")
            );
            assert_eq!(
                gtk_ini_value(&light, "Settings", "gtk-application-prefer-dark-theme").as_deref(),
                Some("0")
            );
            assert_eq!(
                gtk_ini_value(&light, "Settings", "gtk-font-name").as_deref(),
                Some(FONT_NAME)
            );

            apply_gtk_config_with_save(
                which,
                &path,
                &GtkSettings {
                    tone: Tone::Dark,
                    desktop_theme: Some("adw-gtk3"),
                    themes: &themes,
                    icons: &IconThemes::default(),
                },
                &mut state,
                |_| Ok(()),
            )
            .unwrap();
            let dark = fs::read_to_string(&path).unwrap();
            assert_eq!(
                gtk_ini_value(&dark, "Settings", "gtk-theme-name").as_deref(),
                Some("adw-gtk3-dark")
            );
            assert_eq!(
                gtk_ini_value(&dark, "Settings", "gtk-application-prefer-dark-theme").as_deref(),
                Some("1")
            );
            assert_eq!(
                gtk_ini_value(&dark, "Settings", "gtk-font-name").as_deref(),
                Some(FONT_NAME)
            );

            restore_gtk_config_with_save(which, &path, &mut state, |_| Ok(())).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
            assert!(which.saved(&state).is_none());
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn a_gtk_settings_file_kanade_created_is_removed_on_restore() {
        let themes = GTK_THEMES.map(String::from);
        for which in GtkConfig::ALL {
            let root = temp_dir("gtk-created");
            let path = gtk_settings_path(&root, which);
            let mut state = SyncState::default();

            apply_gtk_config_with_save(
                which,
                &path,
                &GtkSettings {
                    tone: Tone::Light,
                    desktop_theme: Some("adw-gtk3"),
                    themes: &themes,
                    icons: &IconThemes::default(),
                },
                &mut state,
                |_| Ok(()),
            )
            .unwrap();
            assert!(path.is_file());
            assert_eq!(
                gtk_ini_value(
                    &fs::read_to_string(&path).unwrap(),
                    "Settings",
                    "gtk-application-prefer-dark-theme"
                )
                .as_deref(),
                Some("0")
            );

            restore_gtk_config_with_save(which, &path, &mut state, |_| Ok(())).unwrap();
            assert!(!path.exists());
            assert!(which.saved(&state).is_none());
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn a_symlinked_gtk_settings_file_is_refused_for_both_dirs() {
        let themes = GTK_THEMES.map(String::from);
        let original =
            "[Settings]\ngtk-theme-name=adw-gtk3-dark\ngtk-application-prefer-dark-theme=1\n";
        for which in GtkConfig::ALL {
            let root = temp_dir("gtk-symlink");
            let path = gtk_settings_path(&root, which);
            let target = root.join("real-settings.ini");
            fs::write(&target, original).unwrap();
            std::os::unix::fs::symlink(&target, &path).unwrap();

            let mut state = SyncState::default();
            assert!(
                apply_gtk_config_with_save(
                    which,
                    &path,
                    &GtkSettings {
                        tone: Tone::Light,
                        desktop_theme: None,
                        themes: &themes,
                        icons: &IconThemes::default()
                    },
                    &mut state,
                    |_| Ok(()),
                )
                .is_err()
            );
            assert!(which.saved(&state).is_none());

            let mut state = SyncState::default();
            *which.slot(&mut state) = Some(SavedGtkConfig {
                theme: None,
                prefer_dark: SavedValue {
                    before: Some(String::from("1")),
                    applied: String::from("0"),
                    pending: None,
                },
                icon_theme: None,
                cursor_theme: None,
                font_name: None,
                created: false,
            });
            assert!(restore_gtk_config_with_save(which, &path, &mut state, |_| Ok(())).is_err());
            assert!(which.saved(&state).is_some(), "state is kept to retry");

            assert!(
                fs::symlink_metadata(&path)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(fs::read_to_string(&target).unwrap(), original);
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn old_sync_state_with_gtk3_but_no_gtk4_still_loads() {
        let state: SyncState = serde_json::from_str(
            r#"{"gtk3":{"theme":null,"prefer_dark":{"before":"1","applied":"0","pending":null},"created":false}}"#,
        )
        .unwrap();
        assert!(state.gtk3.is_some());
        assert!(state.gtk4.is_none());
    }

    #[test]
    fn restore_leaves_a_gtk_dir_kanade_never_applied_to_alone() {
        let root = temp_dir("gtk-untouched");
        let path = gtk_settings_path(&root, GtkConfig::Four);
        let original =
            "[Settings]\ngtk-theme-name=adw-gtk3-dark\ngtk-application-prefer-dark-theme=1\n";
        fs::write(&path, original).unwrap();
        let mut state: SyncState = serde_json::from_str(
            r#"{"gtk3":{"theme":null,"prefer_dark":{"before":"1","applied":"0","pending":null},"created":false}}"#,
        )
        .unwrap();

        restore_gtk_config_with_save(GtkConfig::Four, &path, &mut state, |_| Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert!(state.gtk3.is_some(), "the gtk-3.0 state is kept");

        // even a symlink is left alone when there is no state for the dir
        fs::remove_file(&path).unwrap();
        let target = root.join("real-settings.ini");
        fs::write(&target, "keep\n").unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        restore_gtk_config_with_save(GtkConfig::Four, &path, &mut state, |_| Ok(())).unwrap();
        assert!(
            fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep\n");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn old_sync_state_without_gtk3_fields_still_loads() {
        let state: SyncState =
            serde_json::from_str(r#"{"desktop":{},"qt5ct":null,"qt6ct":null}"#).unwrap();
        assert!(state.gtk3.is_none());
        assert!(state.zen.is_empty());
        assert!(!state.zen_restore_pending);
    }

    #[test]
    fn ini_lookup_and_restore_follow_the_last_duplicate_key() {
        let text = "[Appearance]\nstyle=managed\nstyle=UserChanged\n";
        assert_eq!(
            ini_value(text, "Appearance", "style").as_deref(),
            Some("UserChanged")
        );

        let mut restored = text.to_owned();
        restore_ini_value(
            &mut restored,
            "Appearance",
            "style",
            &SavedValue {
                before: Some(String::from("original")),
                applied: String::from("managed"),
                pending: None,
            },
        );
        assert_eq!(restored, text);
    }

    #[test]
    fn gtk_sections_keep_internal_whitespace_distinct_during_restore() {
        let text = "[Settings]\ngtk-theme-name=UserChanged\n[ Settings ]\ngtk-theme-name=managed\n";
        assert_eq!(
            gtk_ini_value(text, "Settings", "gtk-theme-name").as_deref(),
            Some("UserChanged")
        );
        assert_eq!(
            ini_value(text, "Settings", "gtk-theme-name").as_deref(),
            Some("managed")
        );

        let mut restored = text.to_owned();
        restore_gtk_ini_value(
            &mut restored,
            "Settings",
            "gtk-theme-name",
            &SavedValue {
                before: Some(String::from("original")),
                applied: String::from("managed"),
                pending: None,
            },
        );
        assert_eq!(restored, text);

        let mut exact_section = gtk_ini_set(
            "[Settings]\ngtk-theme-name=old\n[ Settings ]\ngtk-theme-name=keep\n",
            "Settings",
            "gtk-theme-name",
            "managed",
        );
        assert_eq!(
            exact_section,
            "[Settings]\ngtk-theme-name=managed\n[ Settings ]\ngtk-theme-name=keep\n"
        );
        exact_section =
            String::from("[Settings]\ngtk-theme-name=managed\n[ Settings ]\ngtk-theme-name=keep\n");
        restore_gtk_ini_value(
            &mut exact_section,
            "Settings",
            "gtk-theme-name",
            &SavedValue {
                before: None,
                applied: String::from("managed"),
                pending: None,
            },
        );
        assert_eq!(
            exact_section,
            "[Settings]\n[ Settings ]\ngtk-theme-name=keep\n"
        );
    }

    #[test]
    fn qt_restore_keeps_values_changed_by_the_user_after_sync() {
        let mut text = String::from(
            "[Appearance]\ncolor_scheme_path=/home/user/custom.conf\ncustom_palette=false\n",
        );
        restore_ini_value(
            &mut text,
            "Appearance",
            "color_scheme_path",
            &SavedValue {
                before: Some(String::from("/home/user/original.conf")),
                applied: String::from("/tmp/simple.conf"),
                pending: None,
            },
        );
        assert_eq!(
            ini_value(&text, "Appearance", "color_scheme_path"),
            Some(String::from("/home/user/custom.conf"))
        );
    }

    #[test]
    fn updates_and_removes_only_the_managed_zen_preferences() {
        let original = "user_pref(\"other.setting\", true);\n";
        let managed = managed_zen_prefs(original, true).unwrap();
        assert!(managed.contains("other.setting"));
        assert!(managed.contains("browser.theme.toolbar-theme\", 2"));
        assert!(!managed.contains("ui.systemUsesDarkTheme"));
        assert_eq!(managed_zen_prefs(&managed, true).unwrap(), managed);
        assert_eq!(managed_zen_prefs(&managed, false).unwrap(), original);
    }

    #[test]
    fn zen_block_keeps_preferences_appended_after_an_unterminated_prefix() {
        let original = "// personal comment";
        let dark = managed_zen_prefs(original, true).unwrap();
        let appended = format!("{dark}\nuser_pref(\"other.setting\", true);\n");
        let expected = "// personal comment\nuser_pref(\"other.setting\", true);\n";
        assert_eq!(managed_zen_prefs(&appended, false).unwrap(), expected);

        let again = managed_zen_prefs(&appended, true).unwrap();
        assert_eq!(again.matches(ZEN_BEGIN).count(), 1);
        assert!(again.contains("other.setting"));
        assert_eq!(managed_zen_prefs(&again, false).unwrap(), expected);
    }

    #[test]
    fn zen_user_js_keeps_unowned_crlf_bytes_when_disabled() {
        let original = "user_pref(\"other.setting\", true);\r\n";
        assert_eq!(managed_zen_prefs(original, false).unwrap(), original);
        let dark = managed_zen_prefs(original, true).unwrap();
        assert!(dark.contains("\r\n"));
        assert_eq!(managed_zen_prefs(&dark, false).unwrap(), original);

        let without_final_newline = "user_pref(\"other.setting\", true);";
        let dark = managed_zen_prefs(without_final_newline, true).unwrap();
        assert_eq!(
            managed_zen_prefs(&dark, false).unwrap(),
            without_final_newline
        );
    }

    #[test]
    fn restores_persisted_zen_prefs_only_while_kanade_owns_them() {
        let mut preferences = BTreeMap::new();
        preferences.insert(
            "browser.theme.toolbar-theme".to_owned(),
            SavedZenPreference {
                before: Some(String::from("0")),
                applied: [String::from("2")].into_iter().collect(),
            },
        );
        preferences.insert(
            "ui.systemUsesDarkTheme".to_owned(),
            SavedZenPreference {
                before: None,
                applied: [String::from("1")].into_iter().collect(),
            },
        );
        let prefs = concat!(
            "user_pref(\"browser.theme.toolbar-theme\", 2);\n",
            "user_pref(\"ui.systemUsesDarkTheme\", 1);\n",
            "user_pref(\"other.setting\", true);\n"
        );
        let restored = restore_zen_pref_values(prefs, &preferences);
        assert!(restored.contains("user_pref(\"browser.theme.toolbar-theme\", 0);"));
        assert!(!restored.contains("ui.systemUsesDarkTheme"));
        assert!(restored.contains("user_pref(\"other.setting\", true);"));

        let user_changed = prefs.replace(
            "browser.theme.toolbar-theme\", 2",
            "browser.theme.toolbar-theme\", 3",
        );
        let restored = restore_zen_pref_values(&user_changed, &preferences);
        assert!(restored.contains("browser.theme.toolbar-theme\", 3"));
    }

    #[test]
    fn zen_restoration_preserves_a_user_change_to_a_previous_tone() {
        let mut preference = SavedZenPreference {
            before: Some(String::from("0")),
            applied: [String::from("2")].into_iter().collect(),
        };
        remember_zen_preference(&mut preference, Some(String::from("2")), String::from("1"));
        assert_eq!(
            preference.applied,
            [String::from("1")].into_iter().collect()
        );

        let preferences =
            BTreeMap::from([(String::from("browser.theme.toolbar-theme"), preference)]);
        let user_changed_to_previous_tone = "user_pref(\"browser.theme.toolbar-theme\", 2);\n";
        assert_eq!(
            restore_zen_pref_values(user_changed_to_previous_tone, &preferences),
            user_changed_to_previous_tone
        );
    }

    #[test]
    fn ambiguous_legacy_zen_values_are_not_restored() {
        let preferences = BTreeMap::from([(
            String::from("browser.theme.toolbar-theme"),
            SavedZenPreference {
                before: Some(String::from("0")),
                applied: [String::from("1"), String::from("2")].into_iter().collect(),
            },
        )]);
        let previous_tone = "user_pref(\"browser.theme.toolbar-theme\", 2);\n";
        assert_eq!(
            restore_zen_pref_values(previous_tone, &preferences),
            previous_tone
        );
    }

    #[test]
    fn cleans_saved_zen_profiles_after_they_are_unregistered() {
        let root = env::temp_dir().join(format!(
            "kanade-zen-unregistered-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let profile = root.join("profile");
        fs::create_dir_all(&profile).unwrap();
        fs::write(
            root.join("profiles.ini"),
            "[Profile0]\nName=other\nIsRelative=1\nPath=other\n",
        )
        .unwrap();
        let original_user_js = "user_pref(\"other.setting\", true);\n";
        fs::write(
            profile.join("user.js"),
            managed_zen_prefs(original_user_js, true).unwrap(),
        )
        .unwrap();
        fs::write(
            profile.join("prefs.js"),
            "user_pref(\"browser.theme.toolbar-theme\", 2);\n",
        )
        .unwrap();

        let preferences = BTreeMap::from([(
            String::from("browser.theme.toolbar-theme"),
            SavedZenPreference {
                before: Some(String::from("0")),
                applied: [String::from("2")].into_iter().collect(),
            },
        )]);
        let mut state = SyncState {
            zen: BTreeMap::from([(
                profile.to_string_lossy().into_owned(),
                SavedZenProfile { preferences },
            )]),
            zen_restore_pending: true,
            ..SyncState::default()
        };

        restore_saved_zen_profiles(&mut state).unwrap();

        assert_eq!(
            fs::read_to_string(profile.join("user.js")).unwrap(),
            original_user_js
        );
        assert_eq!(
            fs::read_to_string(profile.join("prefs.js")).unwrap(),
            "user_pref(\"browser.theme.toolbar-theme\", 0);\n"
        );
        assert!(state.zen.is_empty());
        assert!(!state.zen_restore_pending);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_retired_zen_preference_is_restored_while_sync_keeps_the_rest() {
        let root = env::temp_dir().join(format!(
            "kanade-zen-retired-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let profile = root.join("profile");
        fs::create_dir_all(&profile).unwrap();
        let user_js = managed_zen_prefs("", true).unwrap();
        fs::write(profile.join("user.js"), &user_js).unwrap();
        fs::write(
            profile.join("prefs.js"),
            "user_pref(\"browser.theme.toolbar-theme\", 2);\nuser_pref(\"ui.systemUsesDarkTheme\", 1);\n",
        )
        .unwrap();

        let saved = |before: Option<&str>, applied: &str| SavedZenPreference {
            before: before.map(String::from),
            applied: [String::from(applied)].into_iter().collect(),
        };
        let preferences = BTreeMap::from([
            (
                String::from("browser.theme.toolbar-theme"),
                saved(Some("0"), "2"),
            ),
            (String::from("ui.systemUsesDarkTheme"), saved(None, "1")),
        ]);
        let mut state = SyncState {
            zen: BTreeMap::from([(
                profile.to_string_lossy().into_owned(),
                SavedZenProfile { preferences },
            )]),
            ..SyncState::default()
        };

        retire_zen_preferences(&mut state);
        restore_zen_preferences_with_save(&mut state, |_| Ok(())).unwrap();

        assert_eq!(
            fs::read_to_string(profile.join("user.js")).unwrap(),
            user_js
        );
        assert_eq!(
            fs::read_to_string(profile.join("prefs.js")).unwrap(),
            "user_pref(\"browser.theme.toolbar-theme\", 2);\n"
        );
        let kept = &state.zen[profile.to_string_lossy().as_ref()];
        assert_eq!(
            kept.preferences.keys().collect::<Vec<_>>(),
            ["browser.theme.toolbar-theme"]
        );
        assert!(state.zen_retired.is_empty());
        assert!(!state.zen_restore_pending);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn malformed_appearance_state_does_not_schedule_automatic_retries() {
        let root = env::temp_dir().join(format!(
            "kanade-invalid-appearance-state-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("appearance-sync.json");
        fs::write(&path, b"not json").unwrap();

        let retry = try_restore_zen_preferences_with(|| load_state_at(&path));

        assert!(!retry);
        assert!(!zen_restore_retry_state_with(|| load_state_at(&path)));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn transient_state_read_errors_keep_retrying() {
        let error = StateLoadError {
            kind: io::ErrorKind::WouldBlock,
            message: String::from("temporarily busy"),
        };
        assert!(error.is_retryable());
        let denied = StateLoadError {
            kind: io::ErrorKind::PermissionDenied,
            message: String::from("permission denied"),
        };
        assert!(!denied.is_retryable());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_appearance_state_does_not_schedule_automatic_retries() {
        let root = env::temp_dir().join(format!(
            "kanade-symlink-appearance-state-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let target = root.join("target.json");
        let path = root.join("appearance-sync.json");
        fs::write(&target, b"{}").unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();

        let retry = try_restore_zen_preferences_with(|| load_state_at(&path));

        assert!(!retry);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn failed_final_zen_state_save_keeps_retrying_until_ownership_is_cleared() {
        use std::os::unix::fs::PermissionsExt;

        let root = env::temp_dir().join(format!(
            "kanade-zen-state-save-failure-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let profile = root.join("profile");
        let state_path = root.join("state/appearance-sync.json");
        fs::create_dir_all(&profile).unwrap();
        let original_user_js = "user_pref(\"other.setting\", true);\n";
        fs::write(
            profile.join("user.js"),
            managed_zen_prefs(original_user_js, true).unwrap(),
        )
        .unwrap();
        fs::write(
            profile.join("prefs.js"),
            "user_pref(\"browser.theme.toolbar-theme\", 2);\n",
        )
        .unwrap();
        let preferences = BTreeMap::from([(
            String::from("browser.theme.toolbar-theme"),
            SavedZenPreference {
                before: Some(String::from("0")),
                applied: [String::from("2")].into_iter().collect(),
            },
        )]);
        let initial = SyncState {
            zen: BTreeMap::from([(
                profile.to_string_lossy().into_owned(),
                SavedZenProfile { preferences },
            )]),
            zen_restore_pending: true,
            ..SyncState::default()
        };
        save_state_at(&state_path, &initial).unwrap();
        let mut state = load_state_at(&state_path).unwrap();
        let state_dir = state_path.parent().unwrap();
        fs::set_permissions(state_dir, fs::Permissions::from_mode(0o500)).unwrap();
        let can_write = fs::write(state_dir.join("write-probe"), b"probe").is_ok();

        if can_write {
            fs::remove_file(state_dir.join("write-probe")).unwrap();
            fs::set_permissions(state_dir, fs::Permissions::from_mode(0o700)).unwrap();
            fs::remove_dir_all(root).unwrap();
            return;
        }

        let first_result = restore_zen_preferences_with_save(&mut state, |state| {
            save_state_at(&state_path, state)
        });
        let memory_pending = state.zen_restore_pending;
        let should_retry = should_retry_zen_restore(&first_result, memory_pending);
        let persisted = load_state_at(&state_path);
        let worker_should_retry = zen_restore_retry_state_with(|| load_state_at(&state_path));
        fs::set_permissions(state_dir, fs::Permissions::from_mode(0o700)).unwrap();

        assert!(
            first_result
                .unwrap_err()
                .to_string()
                .contains("Permission denied")
        );
        assert!(!memory_pending);
        assert!(should_retry);
        assert!(worker_should_retry);
        let persisted = persisted.unwrap();
        assert!(persisted.zen_restore_pending);
        assert_eq!(persisted.zen.len(), 1);

        let mut retry_state = load_state_at(&state_path).unwrap();
        let retry_result = restore_zen_preferences_with_save(&mut retry_state, |state| {
            save_state_at(&state_path, state)
        });
        assert!(retry_result.is_ok());
        assert!(!should_retry_zen_restore(
            &retry_result,
            retry_state.zen_restore_pending
        ));
        assert!(!state_path.exists());
        assert_eq!(
            fs::read_to_string(profile.join("user.js")).unwrap(),
            original_user_js
        );
        assert_eq!(
            fs::read_to_string(profile.join("prefs.js")).unwrap(),
            "user_pref(\"browser.theme.toolbar-theme\", 0);\n"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn failed_zen_override_cleanup_keeps_restoration_pending_without_blocking_other_profiles() {
        let root = env::temp_dir().join(format!(
            "kanade-zen-cleanup-failure-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let first = root.join("a-first");
        let healthy = root.join("z-healthy");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&healthy).unwrap();
        let target = root.join("user.js-target");
        fs::write(&target, "managed target\n").unwrap();
        std::os::unix::fs::symlink(&target, first.join("user.js")).unwrap();
        let original_user_js = "user_pref(\"other.setting\", true);\n";
        fs::write(
            healthy.join("user.js"),
            managed_zen_prefs(original_user_js, true).unwrap(),
        )
        .unwrap();
        fs::write(
            healthy.join("prefs.js"),
            "user_pref(\"browser.theme.toolbar-theme\", 2);\n",
        )
        .unwrap();
        let preferences = BTreeMap::from([(
            String::from("browser.theme.toolbar-theme"),
            SavedZenPreference {
                before: Some(String::from("0")),
                applied: [String::from("2")].into_iter().collect(),
            },
        )]);
        let mut state = SyncState {
            zen: BTreeMap::from([
                (
                    first.to_string_lossy().into_owned(),
                    SavedZenProfile::default(),
                ),
                (
                    healthy.to_string_lossy().into_owned(),
                    SavedZenProfile {
                        preferences: preferences.clone(),
                    },
                ),
            ]),
            zen_restore_pending: true,
            ..SyncState::default()
        };

        assert!(restore_saved_zen_profiles(&mut state).is_err());

        assert_eq!(state.zen.len(), 1);
        assert!(state.zen.contains_key(first.to_string_lossy().as_ref()));
        assert!(state.zen_restore_pending);
        assert!(first.join("user.js").is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), "managed target\n");
        assert_eq!(
            fs::read_to_string(healthy.join("user.js")).unwrap(),
            original_user_js
        );
        assert_eq!(
            fs::read_to_string(healthy.join("prefs.js")).unwrap(),
            "user_pref(\"browser.theme.toolbar-theme\", 0);\n"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn inaccessible_zen_profile_retains_state_until_restoration_succeeds() {
        use std::os::unix::fs::PermissionsExt;

        let root = env::temp_dir().join(format!(
            "kanade-zen-inaccessible-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let parent = root.join("parent");
        let profile = parent.join("profile");
        fs::create_dir_all(&profile).unwrap();
        let original_user_js = "user_pref(\"other.setting\", true);\n";
        fs::write(
            profile.join("user.js"),
            managed_zen_prefs(original_user_js, true).unwrap(),
        )
        .unwrap();
        fs::write(
            profile.join("prefs.js"),
            "user_pref(\"browser.theme.toolbar-theme\", 2);\n",
        )
        .unwrap();
        let preferences = BTreeMap::from([(
            String::from("browser.theme.toolbar-theme"),
            SavedZenPreference {
                before: Some(String::from("0")),
                applied: [String::from("2")].into_iter().collect(),
            },
        )]);
        let mut state = SyncState {
            zen: BTreeMap::from([(
                profile.to_string_lossy().into_owned(),
                SavedZenProfile { preferences },
            )]),
            zen_restore_pending: true,
            ..SyncState::default()
        };

        fs::set_permissions(&parent, fs::Permissions::from_mode(0o0)).unwrap();
        let inspection_error = fs::metadata(&profile).err();
        let restoration = restore_saved_zen_profiles(&mut state);
        let remaining_profiles = state.zen.len();
        let pending = state.zen_restore_pending;
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();

        if inspection_error.is_none() {
            fs::remove_dir_all(root).unwrap();
            return;
        }
        assert_eq!(
            inspection_error.unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(restoration.is_err());
        assert_eq!(remaining_profiles, 1);
        assert!(pending);

        restore_saved_zen_profiles(&mut state).unwrap();
        assert!(state.zen.is_empty());
        assert!(!state.zen_restore_pending);
        assert_eq!(
            fs::read_to_string(profile.join("user.js")).unwrap(),
            original_user_js
        );
        assert_eq!(
            fs::read_to_string(profile.join("prefs.js")).unwrap(),
            "user_pref(\"browser.theme.toolbar-theme\", 0);\n"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_malformed_zen_managed_blocks() {
        assert!(managed_zen_prefs("// Kanade appearance sync: begin\n", false).is_err());
        assert!(managed_zen_prefs("// Kanade appearance sync: end\n", false).is_err());
    }

    #[test]
    fn data_dirs_keep_xdg_precedence_while_deduplicating() {
        let paths = unique_paths([
            PathBuf::from("/home/test/.local/share"),
            PathBuf::from("/usr/share"),
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ]);
        assert_eq!(
            paths,
            [
                PathBuf::from("/home/test/.local/share"),
                PathBuf::from("/usr/share"),
                PathBuf::from("/usr/local/share"),
            ]
        );
    }

    #[test]
    fn missing_managed_values_do_not_panic_or_count_as_owned() {
        let mut saved = SavedValue {
            before: None,
            applied: String::from("dark"),
            pending: None,
        };
        begin_saved_update(&mut saved, None, "light");
        assert_eq!(saved.applied, "dark");
        assert_eq!(saved.pending.as_deref(), Some("light"));
        assert_eq!(restore_value(None, &saved), None);
        saved.pending = None;
        assert_eq!(restore_value(None, &saved), None);

        let mut text = String::from("[Appearance]\ncustom_palette=true\n");
        restore_ini_value(
            &mut text,
            "Appearance",
            "style",
            &SavedValue {
                before: Some(String::from("kvantum-dark")),
                applied: String::from("Fusion"),
                pending: None,
            },
        );
        assert_eq!(text, "[Appearance]\ncustom_palette=true\n");
    }

    #[test]
    fn a_stale_parentlock_does_not_keep_a_zen_profile_running() {
        let profile = env::temp_dir().join(format!(
            "kanade-zen-lock-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&profile);
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join(".parentlock"), b"").unwrap();
        assert!(!zen_profile_running(&profile));

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(format!("host+{}", std::process::id()), profile.join("lock")).unwrap();
            assert!(zen_profile_running(&profile));
        }
        fs::remove_dir_all(profile).unwrap();
    }

    #[test]
    fn pending_updates_keep_the_last_applied_value_for_restoration() {
        let mut saved = SavedValue {
            before: Some(String::from("original")),
            applied: String::from("dark"),
            pending: None,
        };
        begin_saved_update(&mut saved, Some(String::from("dark")), "light");
        assert_eq!(saved.before.as_deref(), Some("original"));
        assert_eq!(saved.applied, "dark");
        assert_eq!(saved.pending.as_deref(), Some("light"));
        assert_eq!(
            restore_value(Some("dark"), &saved),
            Some(Some(String::from("original")))
        );
        assert_eq!(
            restore_value(Some("light"), &saved),
            Some(Some(String::from("original")))
        );

        observe_saved_value(&mut saved, Some(String::from("light")));
        assert_eq!(saved.applied, "light");
        assert_eq!(saved.pending, None);
        begin_saved_update(&mut saved, Some(String::from("custom")), "dark");
        assert_eq!(saved.before.as_deref(), Some("custom"));
    }

    #[test]
    fn restores_desktop_values_only_while_kanade_still_owns_them() {
        let saved = SavedValue {
            before: Some(String::from("prefer-light")),
            applied: String::from("prefer-dark"),
            pending: None,
        };
        assert_eq!(
            restore_value(Some("prefer-dark"), &saved),
            Some(Some(String::from("prefer-light")))
        );
        assert_eq!(restore_value(Some("custom"), &saved), None);
    }

    #[test]
    fn a_stalled_helper_is_killed_and_reaped_by_its_deadline() {
        let (_sender, receiver) = mpsc::channel();
        let mut command = Command::new("/bin/sleep");
        command.arg("10");
        let started = Instant::now();

        let result = run(command, Duration::from_millis(60), &receiver);

        assert!(matches!(result, Helper::Done(Err(error)) if error.contains("timed out")));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_new_request_cancels_the_running_helper() {
        let (sender, receiver) = mpsc::channel();
        let newer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(60));
            let mut a = Appearance::default();
            a.tone = Tone::Light;
            sender.send(Request::Set(Box::new(a))).unwrap();
        });
        let mut command = Command::new("/bin/sleep");
        command.arg("10");

        let result = run(command, Duration::from_secs(2), &receiver);
        newer.join().unwrap();

        assert!(matches!(
            result,
            Helper::Superseded(Request::Set(a)) if a.tone == Tone::Light
        ));
    }
}
