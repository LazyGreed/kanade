//! What the machine has, before anything is installed.

use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Same sentence as `scripts/install`.
const NO_PACMAN: &str = "failed to find pacman, Kanade installs on Arch Linux and derivatives only";

pub struct Scan {
    pub lines: Vec<String>,
    /// Non-empty: do not install. The strings are the script's refusal lines.
    pub refusal: Vec<String>,
    pub helper: &'static str,
    pub config: PathBuf,
    /// NVIDIA beside another device. The login screen row starts on niri.
    pub hybrid_nvidia: bool,
}

pub fn scan() -> Scan {
    let mut lines = Vec::new();
    let mut refusal = Vec::new();

    let has_pacman = command_exists("pacman");
    if has_pacman {
        lines.push("pacman: found".to_string());
    } else {
        lines.push("pacman: missing".to_string());
    }

    let helper = if command_exists("paru") {
        "paru"
    } else if command_exists("yay") {
        "yay"
    } else {
        "none"
    };
    lines.push(format!("helper: {helper}"));

    if Path::new("/run/systemd/system").exists() {
        lines.push("systemd: /run/systemd/system".to_string());
    } else {
        lines.push("systemd: /run/systemd/system missing".to_string());
    }

    let machine = uname_m();
    lines.push(format!("machine: {machine}"));
    refusal.extend(scan_refusals(has_pacman));

    if command_exists("niri") {
        lines.push("niri: on PATH".to_string());
    } else {
        lines.push("niri: not on PATH".to_string());
    }

    let config = config_home().join("niri/config.kdl");
    if config.exists() {
        lines.push(format!("niri config: {} exists", config.display()));
    } else {
        lines.push(format!("niri config: {} missing", config.display()));
    }

    let umbriel_config = config_home().join("umbriel/config.toml");
    if umbriel_config.exists() {
        lines.push(format!(
            "umbriel config: {} exists",
            umbriel_config.display()
        ));
    } else {
        lines.push(format!(
            "umbriel config: {} missing",
            umbriel_config.display()
        ));
    }

    if local_bin_on_path() {
        lines.push("~/.local/bin: on PATH".to_string());
    } else {
        lines.push("~/.local/bin: not on PATH".to_string());
    }

    lines.push(notification_line());

    Scan {
        lines,
        refusal,
        helper,
        config,
        hybrid_nvidia: hybrid_nvidia(),
    }
}

fn hybrid_nvidia() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return false;
    };
    let mut nvidia = false;
    let mut devices = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with("card") {
            continue;
        }
        let device = entry.path().join("device");
        let Ok(vendor) = std::fs::read_to_string(device.join("vendor")) else {
            continue;
        };
        if vendor.trim() == "0x10de" {
            nvidia = true;
        }
        let real = std::fs::canonicalize(&device).unwrap_or(device);
        if !devices.contains(&real) {
            devices.push(real);
        }
    }
    nvidia && devices.len() >= 2
}

fn notification_line() -> String {
    if !command_exists("busctl") {
        return "notifications: busctl not found".to_string();
    }
    let output = Command::new("busctl")
        .args(["--user", "status", "org.freedesktop.Notifications"])
        .output();
    let Ok(output) = output else {
        return "notifications: busctl failed".to_string();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        if let Some(owner) = line.strip_prefix("Comm=") {
            if owner.is_empty() {
                return "notifications: no owner".to_string();
            }
            return format!("notifications: {owner}");
        }
    }
    "notifications: no owner".to_string()
}

fn command_exists(name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;

    if name.is_empty() {
        return false;
    }
    let is_executable = |path: &Path| {
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
    };
    if name.contains('/') {
        return is_executable(Path::new(name));
    }
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&paths).any(|dir| is_executable(&dir.join(name)))
}

fn uname_m() -> String {
    let Ok(output) = Command::new("uname").arg("-m").output() else {
        return "unknown".to_string();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let machine = text.trim();
    if machine.is_empty() {
        "unknown".to_string()
    } else {
        machine.to_string()
    }
}

fn config_home() -> PathBuf {
    if let Some(path) = env::var_os("XDG_CONFIG_HOME")
        && !path.is_empty()
    {
        return PathBuf::from(path);
    }
    home().join(".config")
}

fn home() -> PathBuf {
    env::var_os("HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn path_contains_local_bin(path: &str, home: &str) -> bool {
    // the same containment test as scripts/install, not a canonicalized path
    format!(":{path}:").contains(&format!(":{home}/.local/bin:"))
}

fn local_bin_on_path() -> bool {
    let Ok(path) = env::var("PATH") else {
        return false;
    };
    let Ok(home) = env::var("HOME") else {
        return false;
    };
    path_contains_local_bin(&path, &home)
}

pub fn quit_code(scan: &Scan) -> i32 {
    if scan.refusal.is_empty() { 0 } else { 1 }
}

pub fn stdio_is_tty() -> bool {
    io::IsTerminal::is_terminal(&io::stdin()) && io::IsTerminal::is_terminal(&io::stdout())
}

fn scan_refusals(has_pacman: bool) -> Vec<String> {
    let mut refusal = Vec::new();
    if !has_pacman {
        refusal.push(NO_PACMAN.to_string());
    }
    refusal
}

#[cfg(test)]
mod tests {
    use super::{NO_PACMAN, path_contains_local_bin, scan_refusals};

    #[test]
    fn allows_hosts_when_pacman_is_present() {
        assert!(scan_refusals(true).is_empty());
    }

    #[test]
    fn refuses_when_pacman_is_missing() {
        assert_eq!(scan_refusals(false), vec![NO_PACMAN.to_string()]);
    }

    #[test]
    fn detects_local_bin_on_path() {
        assert!(path_contains_local_bin(
            "/usr/bin:/home/user/.local/bin:/bin",
            "/home/user"
        ));
        assert!(!path_contains_local_bin(
            "/usr/bin:/home/user/.cargo/bin:/bin",
            "/home/user"
        ));
    }
}
