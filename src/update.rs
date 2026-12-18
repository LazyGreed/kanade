//! `kanade update` builds main with Cargo, then refreshes the user unit.
//! A failed build leaves the installed binary as it was. The unit always runs
//! `$HOME/.local/bin/kanade`, independent of `CARGO_HOME`.

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::atomic::{self, Mode};
use crate::cli;
use crate::config;

const SYNC_UNIT_ENV: &str = "KANADE_UPDATE_SYNC_UNIT";

pub fn run() -> ExitCode {
    let unit = match unit_path() {
        Ok(path) => path,
        Err(why) => return fail(&why),
    };
    if std::env::var_os(SYNC_UNIT_ENV).is_some() {
        return sync_unit(&unit, include_bytes!("../dist/kanade.service"), Vec::new());
    }
    let dest = match binary() {
        Ok(path) => path,
        Err(why) => return fail(&why),
    };
    // Cargo builds in its own checkout and installs only after compilation succeeds.
    let Some(root) = dest.parent().and_then(Path::parent) else {
        return fail("invalid binary path");
    };
    let status = Command::new("cargo")
        .args([
            "install",
            "--locked",
            "--git",
            "https://github.com/LazyGreed/kanade",
            "--branch",
            "main",
            "--root",
        ])
        .arg(root)
        .args(["--force", "kanade"])
        .status();
    match status {
        Ok(status) if status.success() => {}
        Ok(_) => return fail("Cargo build failed"),
        Err(why) => return fail(&format!("could not start cargo: {why}")),
    }

    let built = format!("built and installed {}", dest.display());
    // Delegate unit installation to the newly built binary so it writes its own embedded unit.
    match Command::new(&dest)
        .arg("update")
        .env(SYNC_UNIT_ENV, "1")
        .output()
    {
        Ok(output) if output.status.success() => {
            let mut lines = vec![built];
            let child_out = String::from_utf8_lossy(&output.stdout);
            let child_out = child_out.trim_end();
            if !child_out.is_empty() {
                lines.push(child_out.to_owned());
            }
            return cli::print(&format!("{}\n", lines.join("\n")), ExitCode::SUCCESS);
        }
        Ok(output) => {
            let mut lines = vec![built];
            let child_out = String::from_utf8_lossy(&output.stdout);
            let child_out = child_out.trim_end();
            if !child_out.is_empty() {
                lines.push(child_out.to_owned());
            }
            let child_err = String::from_utf8_lossy(&output.stderr);
            let child_err = child_err.trim_end();
            if !child_err.is_empty() {
                lines.push(child_err.to_owned());
            }
            return cli::print(&format!("{}\n", lines.join("\n")), ExitCode::FAILURE);
        }
        Err(_) => {}
    }

    // Fallback if the newly installed binary could not be executed directly.
    sync_unit(&unit, include_bytes!("../dist/kanade.service"), vec![built])
}

fn sync_unit(unit: &Path, unit_bytes: &[u8], mut lines: Vec<String>) -> ExitCode {
    match install_unit(unit, unit_bytes) {
        Ok(Unit::Replaced(backup)) => {
            lines.push(format!(
                "replaced {}, the old one is {}",
                unit.display(),
                backup.display()
            ));
        }
        Ok(Unit::Unchanged) => lines.push("unit unchanged".to_owned()),
        Ok(Unit::Installed) => lines.push(format!("installed {}", unit.display())),
        Err(why) => {
            lines.push(format!("failed: {why}"));
            return cli::print(&format!("{}\n", lines.join("\n")), ExitCode::FAILURE);
        }
    }

    if let Err(why) = reload_unit() {
        lines.push(format!("failed: {why}"));
        return cli::print(&format!("{}\n", lines.join("\n")), ExitCode::FAILURE);
    }

    match restart_if_active() {
        Ok(true) => lines.push("restarted kanade.service".to_owned()),
        Ok(false) => lines.push("kanade.service is not running".to_owned()),
        Err(why) => {
            lines.push(format!("failed: {why}"));
            return cli::print(&format!("{}\n", lines.join("\n")), ExitCode::FAILURE);
        }
    }

    cli::print(&format!("{}\n", lines.join("\n")), ExitCode::SUCCESS)
}

fn fail(text: &str) -> ExitCode {
    eprintln!("kanade: {text}");
    ExitCode::FAILURE
}

fn binary_in(home: &str) -> PathBuf {
    PathBuf::from(home).join(".local/bin/kanade")
}

fn binary() -> Result<PathBuf, String> {
    let home = std::env::var("HOME").map_err(|_| "failed: HOME is not set".to_string())?;
    Ok(binary_in(&home))
}

fn unit_path() -> Result<PathBuf, String> {
    let home = std::env::var("HOME").map_err(|_| "failed: HOME is not set".to_string())?;
    config::base("XDG_CONFIG_HOME", ".config", Some(&home))
        .map(|dir| dir.join("systemd/user/kanade.service"))
        .ok_or_else(|| "failed: HOME is not set".to_string())
}

enum Unit {
    Replaced(PathBuf),
    Unchanged,
    Installed,
}

fn install_unit(path: &Path, bytes: &[u8]) -> Result<Unit, String> {
    const UNIT_LIMIT: u64 = 256 * 1024;
    let existing = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
    {
        Ok(file) => {
            let meta = file.metadata().map_err(|error| error.to_string())?;
            if !meta.is_file() {
                return Err(format!(
                    "refusing to overwrite non-regular unit path {}",
                    path.display()
                ));
            }
            let mut have = Vec::new();
            file.take(UNIT_LIMIT + 1)
                .read_to_end(&mut have)
                .map_err(|error| error.to_string())?;
            if have.len() as u64 > UNIT_LIMIT {
                return Err(format!(
                    "existing unit file {} exceeds 256 KiB",
                    path.display()
                ));
            }
            Some(have)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Err(format!(
                "refusing to overwrite symlinked unit file {}",
                path.display()
            ));
        }
        Err(error) => return Err(error.to_string()),
    };

    if existing.as_deref() == Some(bytes) {
        return Ok(Unit::Unchanged);
    }

    let backup = if let Some(have) = existing {
        let stamp = stamp();
        let mut chosen = None;
        for attempt in 0u32..1000 {
            let name = if attempt == 0 {
                format!("kanade.service.bak.{stamp}")
            } else {
                format!("kanade.service.bak.{stamp}.{attempt}")
            };
            let candidate = path.with_file_name(name);
            let staged = atomic::stage(&candidate, &have, Mode::Exactly(0o644))
                .map_err(|error| error.to_string())?;
            match fs::hard_link(staged.path(), &candidate) {
                Ok(()) => {
                    chosen = Some(candidate);
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.to_string()),
            }
        }
        Some(chosen.ok_or_else(|| String::from("could not allocate unit backup path"))?)
    } else {
        None
    };

    // the unit file only. A drop-in from `systemctl --user edit` lives in kanade.service.d and
    // is not part of this write
    atomic::write(path, bytes, Mode::Exactly(0o644)).map_err(|error| error.to_string())?;

    Ok(match backup {
        Some(backup) => Unit::Replaced(backup),
        None => Unit::Installed,
    })
}

fn stamp() -> String {
    let secs = crate::clock::unix_seconds();
    crate::clock::local_time(secs)
        .or_else(|| {
            chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0).map(|dt| dt.naive_utc())
        })
        .map(|dt| dt.format("%Y%m%d-%H%M%S").to_string())
        .unwrap_or_else(|| "now".to_owned())
}

fn reload_unit() -> Result<(), String> {
    systemctl(&["--user", "daemon-reload"])
}

// true when the unit was running and was restarted; other `kanade` processes are left alone
fn restart_if_active() -> Result<bool, String> {
    let active = Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "kanade.service"])
        .status()
        .map_err(|error| format!("could not ask systemctl ({error})"))?;

    if !active.success() {
        return Ok(false);
    }

    systemctl(&["--user", "try-restart", "kanade.service"])?;
    Ok(true)
}

fn systemctl(args: &[&str]) -> Result<(), String> {
    let output = Command::new("systemctl")
        .args(args)
        .output()
        .map_err(|error| format!("could not ask systemctl ({error})"))?;
    if output.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&output.stderr);
    let why = why.trim();
    Err(if why.is_empty() {
        "systemctl failed".to_owned()
    } else {
        why.to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_unit_is_kept_and_a_drop_in_is_left_alone() {
        let dir =
            std::env::temp_dir().join(format!("kanade-unit-{}-{}", std::process::id(), stamp()));
        let _clean = DirClean(dir.clone());
        fs::create_dir_all(&dir).unwrap();

        let unit = dir.join("kanade.service");
        fs::write(&unit, b"old\n").unwrap();
        let drop_in = dir.join("kanade.service.d/override.conf");
        fs::create_dir_all(drop_in.parent().unwrap()).unwrap();
        fs::write(&drop_in, b"[Service]\n").unwrap();

        assert!(matches!(
            install_unit(&unit, b"old\n").unwrap(),
            Unit::Unchanged
        ));
        assert!(!dir_has_backup(&dir));

        let Unit::Replaced(backup) = install_unit(&unit, b"new\n").unwrap() else {
            panic!("a differing unit was not kept");
        };
        assert_eq!(fs::read(&backup).unwrap(), b"old\n");
        assert_eq!(fs::read(&unit).unwrap(), b"new\n");
        assert_eq!(fs::read(&drop_in).unwrap(), b"[Service]\n");
        assert!(backup.starts_with(&dir));
        assert!(!backup.starts_with(dir.join("kanade.service.d")));
    }

    #[test]
    fn install_unit_refuses_symlinked_unit_file() {
        let dir = std::env::temp_dir().join(format!(
            "kanade-unit-symlink-{}-{}",
            std::process::id(),
            stamp()
        ));
        let _clean = DirClean(dir.clone());
        fs::create_dir_all(&dir).unwrap();

        let target = dir.join("target.service");
        fs::write(&target, b"original\n").unwrap();
        let unit = dir.join("kanade.service");
        std::os::unix::fs::symlink(&target, &unit).unwrap();

        let Err(err) = install_unit(&unit, b"new\n") else {
            panic!("expected symlinked unit file to be refused");
        };
        assert!(err.contains("symlink"), "{err}");
        assert_eq!(fs::read(&target).unwrap(), b"original\n");
        assert!(!dir_has_backup(&dir));
    }

    fn dir_has_backup(dir: &Path) -> bool {
        fs::read_dir(dir).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".bak.")
        })
    }

    struct DirClean(PathBuf);

    impl Drop for DirClean {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn stamp_is_formatted_without_shelling_out() {
        let s = stamp();
        assert_eq!(s.len(), 15, "expected YYYYMMDD-HHMMSS, got {s:?}");
        assert_eq!(s.as_bytes()[8], b'-');
        assert!(
            s.bytes()
                .enumerate()
                .all(|(i, b)| i == 8 || b.is_ascii_digit())
        );
    }

    #[test]
    fn binary_targets_local_bin_and_cargo_root() {
        let dest = binary_in("/home/tester");
        assert_eq!(dest, PathBuf::from("/home/tester/.local/bin/kanade"));
        assert_eq!(
            dest.parent().and_then(Path::parent),
            Some(Path::new("/home/tester/.local"))
        );
    }
}
