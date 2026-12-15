use super::super::*;

// a desktop file id, given with or without its `.desktop`
pub(in crate::config) fn desktop(id: &str) -> String {
    match id.strip_suffix(".desktop") {
        Some(_) => id.to_owned(),
        None => format!("{id}.desktop"),
    }
}

pub(in crate::config) fn millis(value: &Value) -> Result<Duration, String> {
    let ms = value.as_integer().ok_or("expected milliseconds")?;

    u64::try_from(ms)
        .ok()
        .filter(|ms| (SHORTEST..=LONGEST).contains(ms))
        .map(Duration::from_millis)
        .ok_or_else(|| format!("{ms} is outside {SHORTEST}-{LONGEST} ms"))
}

pub(in crate::config) fn pixels(value: &Value, range: Range) -> Result<u32, String> {
    let px = value.as_integer().ok_or("expected whole pixels")?;

    u32::try_from(px)
        .ok()
        .filter(|px| (range.least..=range.most).contains(px))
        .ok_or_else(|| format!("{px} is outside {}-{} px", range.least, range.most))
}

pub fn scale_animation(duration: Duration, speed: u32) -> Duration {
    duration.mul_f64(100.0 / f64::from(speed.clamp(ANIMATION_SPEED.least, ANIMATION_SPEED.most)))
}

pub(in crate::config) fn seconds(value: &Value, range: Range) -> Result<u32, String> {
    let seconds = value.as_integer().ok_or("expected whole seconds")?;

    u32::try_from(seconds)
        .ok()
        .filter(|seconds| (range.least..=range.most).contains(seconds))
        .ok_or_else(|| format!("{seconds} is outside {}-{} s", range.least, range.most))
}

pub(in crate::config) fn minutes(value: &Value, range: Range) -> Result<Duration, String> {
    let minutes = value.as_integer().ok_or("expected whole minutes")?;

    u32::try_from(minutes)
        .ok()
        .filter(|minutes| (range.least..=range.most).contains(minutes))
        .map(|minutes| Duration::from_secs(u64::from(minutes) * 60))
        .ok_or_else(|| format!("{minutes} is outside {}-{} min", range.least, range.most))
}

/*
 * a feed address as the calendar fetches it: `webcal://` is `https://`, `http://` is refused, and
 * nothing else is taken. The reasons never repeat the address, which may hold a secret
 */
pub fn feed(text: &str) -> Result<String, &'static str> {
    const LONGEST: usize = 2048;

    let text = text.trim();
    let scheme = |name: &str| {
        text.get(..name.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(name))
    };

    let rest = if scheme("https://") {
        &text["https://".len()..]
    } else if scheme("webcal://") {
        &text["webcal://".len()..]
    } else if scheme("http://") {
        return Err("http:// is refused, as the feed would be read in the clear; use https://");
    } else {
        return Err("expected an https:// or webcal:// address");
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();

    if text.len() > LONGEST {
        return Err("the address is over 2048 bytes");
    }
    if host.is_empty() || host.starts_with(':') {
        return Err("the address has no host");
    }

    let url = format!("https://{rest}");
    if url
        .bytes()
        .any(|byte| byte.is_ascii_control() || byte == b' ')
        || url.parse::<ureq::http::Uri>().is_err()
    {
        return Err("not a valid address");
    }

    Ok(url)
}

pub(in crate::config) fn kelvin(value: &Value, range: Range) -> Result<u32, String> {
    let kelvin = value.as_integer().ok_or("expected whole kelvin")?;

    u32::try_from(kelvin)
        .ok()
        .filter(|kelvin| (range.least..=range.most).contains(kelvin))
        .ok_or_else(|| format!("{kelvin} is outside {}-{} K", range.least, range.most))
}

pub(in crate::config) fn percent(value: &Value, range: Range) -> Result<u32, String> {
    let percent = value.as_integer().ok_or("expected whole percent")?;

    u32::try_from(percent)
        .ok()
        .filter(|percent| (range.least..=range.most).contains(percent))
        .ok_or_else(|| format!("{percent} is outside {}-{} %", range.least, range.most))
}

pub(in crate::config) fn counted(value: &Value, count: Count) -> Result<u32, String> {
    let number = value
        .as_integer()
        .ok_or_else(|| format!("expected {}", count.expected))?;
    let Range { least, most } = count.range;

    u32::try_from(number)
        .ok()
        .filter(|number| (least..=most).contains(number))
        .ok_or_else(|| format!("{number} is outside {least}-{most} {}", count.unit))
}

// one `[modules]` entry over the Modules off: a Module in the registry on or off by name
pub(in crate::config) fn turn(
    off: &mut Vec<&'static str>,
    name: &str,
    value: &Value,
) -> Result<(), String> {
    let module = modules::ALL
        .iter()
        .find(|module| module.name == name)
        .ok_or_else(|| format!("unknown module modules.{name}"))?;

    match value {
        Value::Boolean(false) if module.name == modules::CORE => Err(format!(
            "modules.{name}: the core module cannot be turned off"
        )),
        Value::Boolean(on) => {
            off.retain(|&other| other != module.name);

            if !on {
                off.push(module.name);
            }

            Ok(())
        }
        _ => Err(format!("modules.{name}: expected true or false")),
    }
}

/*
 * the keys a restart would change between the running config and a read one; a key of each
 * Module for `modules`
 */
pub fn pending(running: &Config, read: &Config) -> Vec<String> {
    let mut pending = Vec::new();

    for setting in settings().filter(|setting| setting.tail.restart) {
        let (was, will) = (setting.kind.value(running), setting.kind.value(read));

        match &setting.kind {
            Kind::Modules(_) => pending.extend(
                modules::ALL
                    .iter()
                    .filter(|module| running.off(module.name) != read.off(module.name))
                    .map(|module| format!("modules.{}", module.name)),
            ),
            _ if was != will => pending.push(setting.key.to_owned()),
            _ => {}
        }
    }

    pending
}

// a read config with the running value of each key that needs a restart
pub fn restarted(running: &Config, read: Config) -> Config {
    let mut next = read;

    for setting in settings().filter(|setting| setting.tail.restart) {
        setting.kind.copy(running, &mut next);
    }

    next
}

/*
 * the defaults as a config file, every key with what it does, one that sets nothing commented
 * with an example: what `kanade config defaults` prints and the wiki's Configuration page shows
 */
pub fn defaults() -> String {
    let config = Config::default();
    let mut sections: Vec<(&str, Vec<String>)> = vec![("", Vec::new())];

    for setting in settings() {
        let (section, key) = match setting.key.rsplit_once('.') {
            _ if setting.kind.table() => (setting.key, ""),
            Some((section, key)) => (section, key),
            None => ("", setting.key),
        };

        let mut lines = Vec::new();
        let mut help = String::from(setting.help);

        match setting.kind {
            Kind::Millis(_) => help.push_str(&format!(", ms {SHORTEST}-{LONGEST}")),
            Kind::Pixels(range, _) => {
                help.push_str(&format!(", px {}-{}", range.least, range.most))
            }
            Kind::Percent(range, _) => {
                help.push_str(&format!(", % {}-{}", range.least, range.most))
            }
            Kind::Seconds(range, _) => {
                help.push_str(&format!(", s {}-{}", range.least, range.most))
            }
            Kind::Minutes(range, _) => {
                help.push_str(&format!(", min {}-{}", range.least, range.most))
            }
            Kind::Kelvin(range, _) => help.push_str(&format!(", K {}-{}", range.least, range.most)),
            Kind::Count(count, _) => help.push_str(&format!(
                ", {} {}-{}",
                count.unit, count.range.least, count.range.most
            )),
            _ => {}
        }
        if setting.tail.restart {
            help.push_str(", takes a restart");
        }
        if setting.tail.per_output {
            help.push_str(", per output");
        }
        lines.push(format!("# {help}"));

        // a key that sets nothing by default shows its example, commented
        let (comment, value) = match setting.kind.value(&config) {
            Some(value) => ("", Some(value)),
            None => (
                "# ",
                setting.tail.example.map(|example| {
                    example
                        .parse::<Value>()
                        .expect("a setting's example is a TOML value")
                }),
            ),
        };

        match value {
            Some(Value::Table(table)) if setting.kind.table() => lines.extend(
                table
                    .iter()
                    .map(|(key, value)| format!("{comment}{key} = {value}")),
            ),
            Some(value) => lines.push(format!("{comment}{key} = {value}")),
            None => {}
        }

        match sections.iter_mut().find(|(name, _)| *name == section) {
            Some((_, entries)) => entries.push(lines.join("\n")),
            None => sections.push((section, vec![lines.join("\n")])),
        }
    }

    // an output's own keys, each with its default, commented
    let mut output = vec![String::from(
        "# for the output of this name only, over the keys above from any file",
    )];
    for setting in settings().filter(|setting| setting.tail.per_output) {
        if let Some(value) = setting.kind.value(&config) {
            output.push(format!("# {} = {value}", setting.key));
        }
    }
    sections.push(("output.\"eDP-1\"", vec![output.join("\n")]));

    sections
        .into_iter()
        .filter(|(_, entries)| !entries.is_empty())
        .map(|(section, entries)| match section {
            "" => entries.join("\n\n"),
            section => format!("[{section}]\n{}", entries.join("\n")),
        })
        .collect::<Vec<_>>()
        .join("\n\n")
        + "\n"
}
