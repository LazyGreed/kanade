//! Enabling saves the reviewed source. Running by name never reopens the original file.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{execute, live, preview, source};
use crate::{atomic, config};

const USAGE: &str = "usage: kanade plugin list | inspect|run <script> | inspect-manifest|enable <manifest.toml> | inspect-named|run-named|disable <name>";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    name: String,
    output: String,
    producer: String,
}

fn check_name(name: &str) -> Result<(), String> {
    if !live::valid_id(name) || name.starts_with('.') {
        return Err("expected a plugin name of 1–64 ASCII letters, digits, underscores, hyphens or non-leading periods".into());
    }
    Ok(())
}

impl Manifest {
    fn parse(data: &str) -> Result<Self, String> {
        let manifest: Self = toml::from_str(data).map_err(
            |_| "expected a TOML manifest with version, name, output and inline producer",
        )?;
        check_name(&manifest.name)?;
        if manifest.version != 1 || !matches!(manifest.output.as_str(), "widget" | "island") {
            return Err("expected manifest version 1 and output 'widget' or 'island'".into());
        }
        if manifest.producer.trim().is_empty() || manifest.producer.contains('\0') {
            return Err("expected a nonempty producer without NUL bytes".into());
        }
        Ok(manifest)
    }

    fn inspect(&self) -> String {
        format!(
            "{} v1 ({})\n{}",
            self.name,
            self.output,
            preview(&self.producer)
        )
    }
}

fn state() -> Result<PathBuf, String> {
    let home = std::env::var("HOME").ok();
    config::base("XDG_STATE_HOME", ".local/state", home.as_deref())
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("kanade/plugins"))
        .ok_or_else(|| "expected absolute XDG_STATE_HOME or HOME".into())
}

fn entry(dir: &Path, name: &str) -> Result<PathBuf, String> {
    check_name(name)?;
    if !super::super::private_dir(dir)? {
        return Err("no enabled plugins".into());
    }
    Ok(dir.join(format!("{name}.toml")))
}

fn enable(dir: &Path, data: &str, manifest: &Manifest) -> Result<String, String> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("cannot create plugin state: {e}"))?;
    let path = entry(dir, &manifest.name)?;
    // Link the complete snapshot without replacing a previously approved name.
    let staged =
        atomic::stage(&path, data.as_bytes(), atomic::Mode::Private).map_err(|e| e.to_string())?;
    fs::hard_link(staged.path(), path)
        .map_err(|e| format!("cannot enable plugin (disable an existing name first): {e}"))?;
    Ok(format!("Enabled {} (not executed)\n", manifest.name))
}

fn named(dir: &Path, verb: &str, name: &str) -> Result<String, String> {
    let path = entry(dir, name)?;
    if verb == "disable" {
        fs::remove_file(path).map_err(|e| format!("cannot disable {name}: {e}"))?;
        return Ok(format!("Disabled {name}\n"));
    }
    let manifest = enabled(&path, name)?;
    match verb {
        "inspect-named" => Ok(manifest.inspect()),
        "run-named" => execute(&manifest.producer, Some(&manifest.output)),
        _ => Err(USAGE.into()),
    }
}

fn enabled(path: &Path, name: &str) -> Result<Manifest, String> {
    let manifest = Manifest::parse(&source(path, true)?)?;
    if manifest.name != name {
        return Err("enabled manifest name mismatch".into());
    }
    Ok(manifest)
}

fn list(dir: &Path) -> Result<String, String> {
    let mut result = String::new();
    for name in super::super::private_entries(dir)? {
        let manifest = enabled(&entry(dir, &name)?, &name)?;
        result.push_str(&format!("{name}\t{}\n", manifest.output));
    }
    if result.is_empty() {
        result.push_str("No enabled plugins.\n");
    }
    Ok(result)
}

pub(super) fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["list"] => list(&state()?),
        [verb @ ("inspect-manifest" | "enable"), path] => {
            let data = source(Path::new(path), false)?;
            let manifest = Manifest::parse(&data)?;
            if *verb == "inspect-manifest" {
                Ok(manifest.inspect())
            } else {
                enable(&state()?, &data, &manifest)
            }
        }
        [verb @ ("disable" | "inspect-named" | "run-named"), name] => named(&state()?, verb, name),
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "version=1\nname='focus'\noutput='widget'\nproducer='exit 99'";

    #[test]
    fn rejects_unsupported_or_ambiguous_manifests() {
        for bad in [
            GOOD.replace('1', "2"),
            GOOD.replace("focus", "../x"),
            GOOD.replace("widget", "command"),
            GOOD.replace("exit 99", " "),
            format!("{GOOD}\nautostart=true"),
        ] {
            assert!(Manifest::parse(&bad).is_err());
        }
    }

    #[test]
    fn names_require_explicit_enable_and_cannot_be_overwritten() {
        let dir = std::env::temp_dir().join(format!("kanade-plugin-{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let manifest = Manifest::parse(GOOD).unwrap();
        assert!(named(&dir, "run-named", "focus").is_err());
        enable(&dir, GOOD, &manifest).unwrap();
        assert!(enable(&dir, GOOD, &manifest).is_err());
        assert_eq!(list(&dir).unwrap(), "focus\twidget\n");
        fs::rename(dir.join("focus.toml"), dir.join("other.toml")).unwrap();
        assert!(list(&dir).is_err());
        fs::rename(dir.join("other.toml"), dir.join("focus.toml")).unwrap();
        assert!(
            named(&dir, "inspect-named", "focus")
                .unwrap()
                .contains("exit 99")
        );
        assert!(named(&dir, "disable", "../focus").is_err());
        named(&dir, "disable", "focus").unwrap();
        assert!(named(&dir, "inspect-named", "focus").is_err());
        fs::remove_dir(&dir).unwrap();
        assert_eq!(list(&dir).unwrap(), "No enabled plugins.\n");
    }
}
