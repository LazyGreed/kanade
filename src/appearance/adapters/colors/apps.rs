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

type Theme<'a> = Option<(&'a Scheme, Tone)>;

#[derive(Default)]
pub(super) struct Themes<'a> {
    kitty: Theme<'a>,
    foot: Theme<'a>,
    luciole: Theme<'a>,
    browser: Theme<'a>,
    niri: Theme<'a>,
    umbriel: Theme<'a>,
    obs: Theme<'a>,
}

impl<'a> Themes<'a> {
    pub(super) fn new(scheme: &'a Scheme, tone: Tone, overrides: &str) -> Self {
        let global = Some((scheme, tone));
        let mut themes = Self {
            kitty: global,
            foot: global,
            luciole: global,
            browser: global,
            niri: global,
            umbriel: global,
            obs: global,
        };
        for entry in overrides.split(',') {
            let Some((name, value)) = entry.split_once('=') else {
                continue;
            };
            let target = match name.trim() {
                "kitty" => &mut themes.kitty,
                "foot" => &mut themes.foot,
                "luciole" => &mut themes.luciole,
                "browser" => &mut themes.browser,
                "niri" => &mut themes.niri,
                "umbriel" => &mut themes.umbriel,
                "obs" => &mut themes.obs,
                _ => continue,
            };
            *target = match value.trim() {
                "inherit" => global,
                "off" => None,
                "dark" => Some((scheme, Tone::Dark)),
                "light" => Some((scheme, Tone::Light)),
                _ => continue,
            };
        }
        themes
    }
}

pub(super) fn sync(
    root: &Path,
    themes: Themes<'_>,
    state: &mut SyncState,
    save: impl Fn(&SyncState) -> Result<(), String>,
) -> io::Result<()> {
    let luciole = root.join("luciole");
    let export =
        |path: PathBuf, theme: Theme<'_>, make: fn(&Scheme, Tone) -> io::Result<String>| {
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
    let niri = root.join("niri");
    check(
        "niri",
        match themes.niri {
            Some((scheme, tone)) => apply_niri(&niri, scheme, tone),
            None => restore_niri(&niri),
        },
    );
    let kitty = root.join("kitty");
    check(
        "kitty",
        match themes.kitty {
            Some((scheme, tone)) => apply_kitty(&kitty, scheme, tone),
            None => restore_kitty(&kitty),
        },
    );
    let umbriel = root.join("umbriel");
    check(
        "umbriel",
        match themes.umbriel {
            Some((scheme, tone)) => apply_umbriel_to(&umbriel, scheme, tone),
            None => restore_umbriel_from(&umbriel),
        },
    );
    let obs = root.join("obs-studio");
    check(
        "obs",
        match themes.obs {
            Some((scheme, tone)) => apply_obs_to(&obs, scheme, tone, state, &save),
            None => restore_obs_from(&obs, state, &save),
        },
    );
    check(
        "browser",
        export(root.join("kanade/browser.css"), themes.browser, browser),
    );
    if luciole.is_dir() {
        check(
            "luciole",
            export(luciole.join("colors.toml"), themes.luciole, luciole_colors),
        );
        check(
            "luciole shape",
            luciole_shape(&luciole.join("config.toml"), themes.luciole),
        );
    }
    let foot = root.join("foot/colors.ini");
    match themes.foot {
        None => check("foot", remove_generated(&foot).map(drop)),
        Some(_) => match foot_included(root, &foot) {
            Ok(true) => check("foot", export(foot, themes.foot, foot_colors)),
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
        format!(
            "# {HEADER} (generated scale {scale})\n[browser]\ncolor_scheme = \"auto\"\ncorner_radius_scale = {scale}\n"
        )
    };
    let legacy = |scale: &str| {
        format!("# {HEADER} (generated scale {scale})\n[browser]\ncorner_radius_scale = {scale}\n")
    };
    // The original scale distinguishes a user edit from a generated preset.
    let current = read_regular(path)?;
    if let Some(text) = &current
        && !["0.0", "0.83", "1.0"]
            .iter()
            .any(|scale| text == &config(scale) || text == &legacy(scale))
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
    let mut main = true;
    Ok(text.lines().any(|line| {
        let line = line.split_once('#').map_or(line, |(text, _)| text).trim();
        if line.starts_with('[') {
            main = line == "[main]";
            return false;
        }
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        if !main || key.trim() != "include" {
            return false;
        }
        let value = value.trim();
        if value.ends_with('/') || value.ends_with("/.") {
            return false;
        }
        if let Some(relative) = value.strip_prefix("~/") {
            super::super::home_dir().is_some_and(|home| {
                foot_path_matches(&home.join(relative.trim_start_matches('/')), path)
            })
        } else {
            foot_path_matches(Path::new(value), path)
        }
    }))
}

fn foot_path_matches(include: &Path, path: &Path) -> bool {
    if !include.is_absolute() || include.file_name() != path.file_name() {
        return false;
    }
    if include == path {
        return true;
    }
    // Resolve .. through symlinks, leaving the possibly missing export untouched.
    let (Some(parent), Some(target)) = (include.parent(), path.parent()) else {
        return false;
    };
    matches!((parent.canonicalize(), target.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn foot_colors(scheme: &Scheme, tone: Tone) -> io::Result<String> {
    let mut text = format!("# {HEADER}\n[main]\ninitial-color-theme={}\n", tone.name());
    for palette in [Tone::Dark, Tone::Light] {
        text.push_str(&format!("[colors-{}]\n", palette.name()));
        text.push_str(&render(FOOT, scheme.roles(palette))?.replace("=#", "="));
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
