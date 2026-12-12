//! The command line, and finding the install script it runs.

use std::env;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "usage: kanade-install [--script PATH] [--shell-only] [--no-niri] [--niri] [--sddm] [--sddm-greeter keep|niri] [--optional]";

pub struct Args {
    pub script: PathBuf,
    pub shell_only: bool,
    pub no_niri: bool,
    pub niri: bool,
    pub sddm: bool,
    /// `Some` when `--sddm-greeter` was passed. `true` is niri.
    pub greeter_niri: Option<bool>,
    pub optional: bool,
}

pub fn parse_args() -> Args {
    let mut script = None;
    let mut shell_only = false;
    let mut no_niri = false;
    let mut niri = false;
    let mut sddm = false;
    let mut greeter_niri = None;
    let mut optional = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "--shell-only" => shell_only = true,
            "--no-niri" => no_niri = true,
            "--niri" => niri = true,
            "--sddm" => sddm = true,
            "--sddm-greeter" => {
                let Some(value) = args.next() else {
                    eprintln!("{USAGE}");
                    std::process::exit(2);
                };
                greeter_niri = Some(match value.as_str() {
                    "keep" => false,
                    "niri" => true,
                    _ => {
                        eprintln!("{USAGE}");
                        std::process::exit(2);
                    }
                });
            }
            "--optional" => optional = true,
            "--script" => {
                let Some(path) = args.next() else {
                    eprintln!("{USAGE}");
                    std::process::exit(2);
                };
                script = Some(PathBuf::from(path));
            }
            other if !other.starts_with('-') && script.is_none() => {
                script = Some(PathBuf::from(other));
            }
            _ => {
                eprintln!("{USAGE}");
                std::process::exit(2);
            }
        }
    }
    let script = match resolve_script(script) {
        Ok(script) => script,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(1);
        }
    };
    Args {
        script,
        shell_only,
        no_niri,
        niri,
        sddm,
        greeter_niri,
        optional,
    }
}

/// The install script: `--script PATH` when given, else the copy a package installs under the
/// binary's prefix. The working directory, and any checkout above it, is never searched.
fn resolve_script(explicit: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        return if path.is_file() {
            Ok(path)
        } else {
            Err(format!("failed to find install script {}", path.display()))
        };
    }
    let exe =
        env::current_exe().map_err(|err| format!("failed to find the install script: {err}"))?;
    let exe_dir = exe
        .parent()
        .ok_or_else(|| "failed to find install script; pass --script PATH".to_string())?;
    find_script(exe_dir)
        .ok_or_else(|| "failed to find install script; pass --script PATH".to_string())
}

fn find_script(exe_dir: &Path) -> Option<PathBuf> {
    candidates(exe_dir).into_iter().find(|path| path.is_file())
}

/// Where a package puts the install script, relative to the binary: `share/kanade` under the
/// prefix (`/usr/bin` reads `/usr/share/kanade/install.sh`). A checkout is not a package; run
/// it with `--script PATH`.
fn candidates(exe_dir: &Path) -> Vec<PathBuf> {
    let prefix = exe_dir.parent().unwrap_or(exe_dir);
    vec![prefix.join("share/kanade/install.sh")]
}

#[cfg(test)]
mod tests {
    use super::{candidates, find_script, resolve_script};

    #[test]
    fn finds_the_packaged_install_script_and_never_a_checkout() {
        let root =
            std::env::temp_dir().join(format!("kanade-test-install-script-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();

        // a checkout's script above the binary is not a candidate
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/install"), "").unwrap();
        assert_eq!(find_script(&bin), None);

        // a package installs it under share/kanade, found from bin/
        std::fs::create_dir_all(root.join("share/kanade")).unwrap();
        std::fs::write(root.join("share/kanade/install.sh"), "").unwrap();
        assert_eq!(
            find_script(&bin),
            Some(root.join("share/kanade/install.sh"))
        );
        assert!(
            candidates(&bin)
                .iter()
                .all(|path| path == &root.join("share/kanade/install.sh"))
        );

        // an explicit path must exist
        assert!(resolve_script(Some(root.join("missing.sh"))).is_err());
        assert_eq!(
            resolve_script(Some(root.join("share/kanade/install.sh"))),
            Ok(root.join("share/kanade/install.sh"))
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
