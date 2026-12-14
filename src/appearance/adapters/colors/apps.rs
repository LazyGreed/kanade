use super::*;

#[cfg(test)]
mod tests;

const BROWSER: &str = include_str!("../templates/browser.css");
const PALETTE: &str = include_str!("../templates/browser-palette.css");
const FOOT: &str = include_str!("../templates/foot.ini");
const LUCIOLE: &[&str] = &[
    "primary",
    "on_primary",
    "primary_container",
    "on_primary_container",
    "secondary",
    "on_secondary",
    "secondary_container",
    "on_secondary_container",
    "tertiary",
    "on_tertiary",
    "tertiary_container",
    "on_tertiary_container",
    "error",
    "on_error",
    "error_container",
    "on_error_container",
    "surface",
    "on_surface",
    "on_surface_variant",
    "surface_container_low",
    "surface_container",
    "surface_container_high",
    "surface_container_highest",
    "outline_variant",
    "shadow",
    "scrim",
    "hover",
    "on_hover",
];

pub(super) fn sync(root: &Path, theme: Option<(&Scheme, Tone)>) -> io::Result<()> {
    let luciole = root.join("luciole");
    let export = |path: PathBuf, make: fn(&Scheme, Tone) -> io::Result<String>| {
        match theme {
            Some((scheme, tone)) => write_generated(&path, &make(scheme, tone)?),
            None => remove_generated(&path),
        }
        .map(drop)
    };
    let mut errors = Vec::new();
    let mut check = |name, result: io::Result<()>| {
        if let Err(error) = result {
            errors.push(format!("{name}: {error}"));
        }
    };
    check("browser", export(root.join("kanade/browser.css"), browser));
    if luciole.is_dir() {
        check(
            "luciole",
            export(luciole.join("colors.toml"), luciole_colors),
        );
        check(
            "luciole shape",
            luciole_shape(&luciole.join("config.toml"), theme),
        );
    }
    let foot = root.join("foot/colors.ini");
    match theme {
        None => check("foot", remove_generated(&foot).map(drop)),
        Some(_) => match foot_included(root, &foot) {
            Ok(true) => check("foot", export(foot, foot_colors)),
            Ok(false) => (),
            Err(error) => check("foot", Err(error)),
        },
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other(errors.join("; ")))
    }
}

fn luciole_colors(scheme: &Scheme, tone: Tone) -> io::Result<String> {
    let mut text = format!("# {HEADER}\n");
    for (section, roles) in [
        ("colors", scheme.roles(tone)),
        ("dark", &scheme.dark),
        ("light", &scheme.light),
    ] {
        text.push_str(&format!("\n[{section}]\n"));
        for &key in LUCIOLE {
            let role = match key {
                "hover" if !roles.contains_key(key) => "surface_container_highest",
                "on_hover" if !roles.contains_key(key) => "on_surface",
                _ => key,
            };
            text.push_str(&format!("{key} = \"{}\"\n", role_color(roles, role)?));
        }
    }
    Ok(text)
}

fn luciole_shape(path: &Path, theme: Option<(&Scheme, Tone)>) -> io::Result<()> {
    let config = |scale: &str| {
        format!("# {HEADER} (generated scale {scale})\n[browser]\ncorner_radius_scale = {scale}\n")
    };
    // The original scale distinguishes a user edit from a generated preset.
    let current = read_regular(path)?;
    if let Some(text) = &current
        && !["0.0", "0.83", "1.0"]
            .iter()
            .any(|scale| text == &config(scale))
    {
        return Ok(());
    }
    if let Some((scheme, tone)) = theme {
        let scale = match radius(scheme.roles(tone)) {
            0 => "0.0",
            1..=10 => "0.83",
            _ => "1.0",
        };
        let updated = config(scale);
        if current.as_ref() != Some(&updated) {
            atomic_write(path, updated.as_bytes())?;
        }
    } else if current.is_some() {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn foot_included(root: &Path, path: &Path) -> io::Result<bool> {
    let Some(text) = read_regular(&root.join("foot/foot.ini"))? else {
        return Ok(false);
    };
    Ok(text.lines().any(|line| {
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        let value = value.trim();
        key.trim() == "include"
            && ((Path::new(value).is_absolute() && Path::new(value) == path)
                || value.strip_prefix("~/").is_some_and(|relative| {
                    super::super::home_dir().is_some_and(|home| home.join(relative) == path)
                }))
    }))
}

fn foot_colors(scheme: &Scheme, tone: Tone) -> io::Result<String> {
    let mut text = format!("# {HEADER}\n[main]\ninitial-color-theme={}\n", tone.name());
    for palette in [Tone::Dark, Tone::Light] {
        text.push_str(&format!("[colors-{}]\n", palette.name()));
        text.push_str(&render(FOOT, &terminal_roles(scheme, palette)?)?.replace("=#", "="));
    }
    Ok(text)
}

fn browser(scheme: &Scheme, tone: Tone) -> io::Result<String> {
    let other = match tone {
        Tone::Dark => Tone::Light,
        Tone::Light => Tone::Dark,
    };
    Ok(BROWSER
        .replace("{{selected}}", &render(PALETTE, scheme.roles(tone))?)
        .replace("{{alternate}}", &render(PALETTE, scheme.roles(other))?)
        .replace("{{alternate_tone}}", other.name()))
}
