//! Local presets only carry global visual preferences. New settings stay private by default.

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use toml::{Table, Value};

use crate::config::{self, Config};
use crate::settings::file::{self, Entry};

pub(super) const LIMIT: usize = 16 * 1024;
const KEYS: &[&str] = &[
    "profile",
    "tone",
    "finish",
    "shape",
    "accent",
    "custom_accent",
    "surface",
    "foreground",
    "gradient_end",
    "gradient_angle",
    "noise",
    "ambient",
    "app_overrides",
    "font",
    "scale",
    "opacity",
    "spacing",
    "radius",
    "blur_enabled",
    "icon_theme",
    "cursor_theme",
];

pub(super) fn check_header(document: &Table) -> Result<(), String> {
    if document.get("version").and_then(Value::as_integer) != Some(1) {
        return Err("expected preset version 1".into());
    }
    let name = document
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if name.trim().is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err("expected a preset name of 1 to 80 characters on one line".into());
    }
    Ok(())
}

pub(super) fn checked(document: &Table) -> Result<&Table, String> {
    check_header(document)?;
    let appearance = document
        .get("appearance")
        .and_then(Value::as_table)
        .filter(|table| !table.is_empty())
        .ok_or("expected preferences in [appearance]")?;
    if document.len() != 3 {
        return Err("a preset may only contain version, name and [appearance]".into());
    }
    for (key, value) in appearance {
        if !KEYS.contains(&key.as_str()) {
            return Err(format!("appearance.{key:?} is not a preset preference"));
        }
        if let Some(text) = value.as_str() {
            let limit = if key == "app_overrides" { LIMIT } else { 256 };
            if text.len() > limit || text.chars().any(char::is_control) {
                return Err(format!(
                    "appearance.{key}: expected one line up to {limit} bytes"
                ));
            }
            if matches!(key.as_str(), "font" | "icon_theme" | "cursor_theme")
                && (!text.chars().any(char::is_alphanumeric)
                    || !text
                        .chars()
                        .all(|c| c.is_alphanumeric() || " ._+-()".contains(c)))
            {
                return Err(format!(
                    "appearance.{key}: expected an installed name without a path"
                ));
            }
        }
    }
    let settings = Table::from_iter([("appearance".to_owned(), Value::Table(appearance.clone()))]);
    if let Some(problem) = config::apply_table(&mut Config::default(), &settings)
        .into_iter()
        .next()
    {
        return Err(problem);
    }
    Ok(appearance)
}

fn snapshot(name: &str, config: &Config) -> Result<String, String> {
    let mut appearance = Table::new();
    for key in KEYS {
        let setting = config::setting(&format!("appearance.{key}"))?;
        if let Some(value) = setting.kind.value(config) {
            appearance.insert((*key).to_owned(), value);
        }
    }
    let document = Table::from_iter([
        ("version".to_owned(), Value::Integer(1)),
        ("name".to_owned(), Value::String(name.to_owned())),
        ("appearance".to_owned(), Value::Table(appearance)),
    ]);
    checked(&document)?;
    let text = toml::to_string(&document).map_err(|error| error.to_string())?;
    check_size(&text)?;
    Ok(text)
}

pub(super) fn export(name: &str, path: Option<&str>) -> Result<String, String> {
    let text = snapshot(name, &config::layers(true).0)?;
    let Some(path) = path else { return Ok(text) };
    save(path, &text)?;
    Ok(format!("Exported {name} to {path}\n"))
}

fn check_size(text: &str) -> Result<(), String> {
    if text.len() > LIMIT {
        return Err("community file exceeds 16 KiB".into());
    }
    Ok(())
}

pub(super) fn save(path: &str, text: &str) -> Result<(), String> {
    check_size(text)?;
    let target = Path::new(path);
    let staged = crate::atomic::stage(target, text.as_bytes(), crate::atomic::Mode::Private)
        .map_err(|error| format!("{path}: {error}"))?;
    fs::hard_link(staged.path(), target).map_err(|error| format!("{path}: {error}"))
}

pub(super) fn read(input: impl Read) -> Result<Table, String> {
    let mut text = String::new();
    input
        .take(LIMIT as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|error| error.to_string())?;
    check_size(&text)?;
    text.parse::<Table>()
        .map_err(|error| format!("invalid TOML: {}", error.message()))
}

pub(super) fn load_file(file: File, label: &str) -> Result<Table, String> {
    let meta = file
        .metadata()
        .map_err(|error| format!("{label}: {error}"))?;
    if !meta.is_file() {
        return Err(format!("{label}: expected a local file"));
    }
    read(file)
}

pub(super) fn load(path: &str) -> Result<Table, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|error| format!("{path}: {error}"))?;
    load_file(file, path)
}

pub(super) fn inspect(path: &str) -> Result<String, String> {
    let document = load(path)?;
    checked(&document)?;
    toml::to_string(&document).map_err(|error| error.to_string())
}

pub(super) fn preview(path: &str) -> Result<String, String> {
    preview_changes(&load(path)?, &config::layers(true).0)
}

fn preview_changes(document: &Table, current: &Config) -> Result<String, String> {
    let appearance = checked(document)?;
    let name = document.get("name").ok_or("missing preset name")?;
    let mut report = format!("Preset {name}\n");
    for (key, value) in appearance {
        let setting = config::setting(&format!("appearance.{key}"))?;
        let action = if setting.kind.value(current).as_ref() == Some(value) {
            "keep"
        } else {
            "set"
        };
        report.push_str(&format!("{action} appearance.{key} = {value}\n"));
    }
    Ok(report)
}

fn edits(document: &Table) -> Result<Vec<Entry>, String> {
    Ok(checked(document)?
        .iter()
        .map(|(key, value)| {
            (
                vec!["appearance".to_owned(), key.clone()],
                Some(value.clone()),
            )
        })
        .collect())
}

pub(super) fn import(path: &str) -> Result<String, String> {
    apply(&load(path)?)
}

pub(super) fn apply(document: &Table) -> Result<String, String> {
    let changes = file::set_all(edits(document)?, &[]).map_err(|refusal| refusal.why)?;
    let restart = changes
        .iter()
        .any(|change| change.was != change.now && change.path[1] == "font");
    let note = if restart {
        " Restart Kanade for the font change."
    } else {
        ""
    };
    let name = document.get("name").ok_or("missing preset name")?;
    Ok(format!("Applied preset {name}.{note}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_only_exports_visual_preferences() {
        let mut config = Config::default();
        config.appearance.font = Some("Open Sauce One".into());
        config.appearance.opacity = 75;
        config.appearance.surface = Some("#123456".into());
        config.appearance.foreground = Some("#abcdef".into());
        config.appearance.gradient_end = Some("#333333".into());
        config.appearance.gradient_angle = 359;
        config.appearance.noise = 100;
        config.appearance.ambient = 37;
        config.appearance.app_overrides = "kitty=dark,foot=light".into();
        config.appearance.icon_theme = Some("Papirus-Dark".into());
        config.clipboard_exclude = Some("secret".into());
        let text = snapshot("Morning", &config).unwrap();
        assert!(!text.contains("secret"));
        let document = read(text.as_bytes()).unwrap();
        let appearance = checked(&document).unwrap();
        assert_eq!(appearance["font"].as_str(), Some("Open Sauce One"));
        assert_eq!(appearance["icon_theme"].as_str(), Some("Papirus-Dark"));
        assert_eq!(appearance["opacity"].as_integer(), Some(75));
        assert_eq!(appearance["surface"].as_str(), Some("#123456"));
        assert_eq!(appearance["foreground"].as_str(), Some("#abcdef"));
        assert_eq!(appearance["gradient_end"].as_str(), Some("#333333"));
        assert_eq!(appearance["gradient_angle"].as_integer(), Some(359));
        assert_eq!(appearance["noise"].as_integer(), Some(100));
        assert_eq!(appearance["ambient"].as_integer(), Some(37));
        assert_eq!(
            appearance["app_overrides"].as_str(),
            Some("kitty=dark,foot=light")
        );
        assert!(!appearance.contains_key("sync"));
        assert_eq!(edits(&document).unwrap().len(), appearance.len());
    }

    #[test]
    fn padded_app_overrides_round_trip_up_to_the_document_limit() {
        let mut config = Config::default();
        config.appearance.app_overrides = "kitty=dark".into();
        let padding = LIMIT - snapshot("Padded", &config).unwrap().len();
        config.appearance.app_overrides = format!("kitty={}dark", " ".repeat(padding));
        let text = snapshot("Padded", &config).unwrap();
        assert_eq!(text.len(), LIMIT);
        let document = read(text.as_bytes()).unwrap();
        assert_eq!(
            checked(&document).unwrap()["app_overrides"].as_str(),
            Some(config.appearance.app_overrides.as_str())
        );

        config.appearance.app_overrides.insert("kitty=".len(), ' ');
        assert!(snapshot("Padded", &config).is_err());
    }

    #[test]
    fn preview_uses_only_validated_incoming_fields() {
        let mut config = Config::default();
        config.appearance.opacity = 80;
        config.appearance.font = Some("Private".into());
        let mut document = read(b"version=1\nname='A'\nappearance.opacity=80".as_slice()).unwrap();
        let report = preview_changes(&document, &config).unwrap();
        assert!(report.contains("keep appearance.opacity = 80"));
        assert!(!report.contains("Private"));
        config.appearance.opacity = 90;
        assert!(
            preview_changes(&document, &config)
                .unwrap()
                .contains("set appearance.opacity = 80")
        );
        document.insert("command".into(), Value::String("rejected".into()));
        assert!(preview_changes(&document, &config).is_err());
    }

    #[test]
    fn partial_preset_touches_only_the_listed_key() {
        let document = read(b"version=1\nname='Small'\nappearance.spacing=90".as_slice()).unwrap();
        assert_eq!(
            edits(&document).unwrap(),
            vec![(
                vec!["appearance".to_owned(), "spacing".to_owned()],
                Some(Value::Integer(90))
            )]
        );
    }

    #[test]
    fn one_invalid_key_refuses_the_whole_batch() {
        for extra in [
            "appearance.opacity=49",
            "appearance.radius=49",
            "appearance.scale='large'",
            "appearance.blur_enabled=1",
            "appearance.finish='unknown'",
            "appearance.custom_accent='red'",
            "appearance.font='../local'",
            "appearance.cursor_theme='a;b'",
            "appearance.surface='red'",
            "appearance.foreground='#abc'",
            "appearance.gradient_end='#12345g'",
            "appearance.gradient_angle=360",
            "appearance.noise=101",
            "appearance.ambient=-1",
            "appearance.app_overrides='kitty=invalid'",
            "appearance.sync=true",
            "clipboard.exclude='secret'",
            "hooks.command=['sh']",
            "[output.panel]",
        ] {
            let text = format!("version=1\nname='Evening'\nappearance.spacing=90\n{extra}");
            assert!(edits(&read(text.as_bytes()).unwrap()).is_err(), "{extra}");
        }
    }

    #[test]
    fn refuses_invalid_metadata_and_large_or_malformed_input() {
        for text in [
            "version=2\nname='A'\nappearance.scale=100",
            "version=1\nname=' '\nappearance.scale=100",
            "version=1\nname='A'\n[appearance]",
        ] {
            assert!(edits(&read(text.as_bytes()).unwrap()).is_err());
        }
        assert!(read(vec![b' '; LIMIT + 1].as_slice()).is_err());
        assert!(read(b"name =".as_slice()).is_err());
    }

    #[test]
    fn load_rejects_symlinks_and_save_is_private_no_clobber() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = std::env::temp_dir().join(format!("kanade-preset-p0-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let file = dir.join("theme.toml");
        let text = "version = 1\nname = \"ok\"\n[appearance]\nscale = 100\n";
        save(file.to_str().unwrap(), text).unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(save(file.to_str().unwrap(), text).is_err());

        let link = dir.join("link.toml");
        symlink(&file, &link).unwrap();
        assert!(load(link.to_str().unwrap()).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
