//! Offline intent matching. Local examples can score existing labels only.
use std::collections::HashSet;
use std::sync::LazyLock;

use super::provider::Fit;

pub(super) mod model;
mod vectors;

static EXAMPLES: LazyLock<String> = LazyLock::new(|| {
    std::env::var("KANADE_LAUNCHER_EXAMPLES")
        .ok()
        .filter(|s| s.len() <= 8192)
        .unwrap_or_default()
});

pub(super) fn score(query: &str, intent: &str) -> Option<Fit> {
    classify(query, intent, &EXAMPLES).or_else(|| vectors::score(query, intent))
}

pub(super) fn assistant_label(query: &str) -> Option<&'static str> {
    ["dnd", "caffeine", "night light", "dimmer", "quieter"]
        .into_iter()
        .find(|label| classify(query, label, "").is_some())
        .or_else(|| vectors::assistant_label(query))
}

fn classify(query: &str, intent: &str, examples: &str) -> Option<Fit> {
    if !(3..=128).contains(&query.len()) {
        return None;
    }
    let phrase = match intent {
        "browser" => matches!(
            query,
            "browse the web" | "surf the web" | "go online" | "open browser"
        ),
        "terminal" => matches!(query, "command line" | "open a shell" | "open terminal"),
        "mail" => matches!(query, "check email" | "read mail" | "inbox"),
        "displays" => matches!(
            query,
            "make text bigger" | "screen size" | "change resolution" | "second screen"
        ),
        "appearance" => matches!(query, "dark mode" | "change theme" | "change colors"),
        "health" => matches!(query, "what is wrong" | "troubleshoot"),
        "dnd" => matches!(
            query,
            "quiet time" | "silence alerts" | "stop interruptions"
        ),
        "caffeine" => matches!(query, "keep screen on" | "prevent sleep"),
        "night light" => matches!(query, "warm the screen" | "reduce eye strain"),
        "dimmer" => matches!(query, "too bright" | "dim the screen"),
        "quieter" => matches!(query, "too loud" | "turn sound down"),
        _ => return None,
    };
    if phrase {
        return Some(Fit::Intent(0));
    }
    if examples.is_empty() {
        return None;
    }
    // One nearest neighbour per intent, by Jaccard distance on word sets.
    let words: HashSet<_> = query.split_whitespace().collect();
    if words.is_empty() {
        return None;
    }
    examples
        .split(';')
        .take(64)
        .filter_map(|row| {
            let (label, example) = row.split_once('=')?;
            if label.trim() != intent || example.len() > 128 {
                return None;
            }
            let sample: HashSet<_> = example.split_whitespace().collect();
            let common = words.intersection(&sample).count();
            let union = words.len() + sample.len() - common;
            (common * 3 >= union * 2).then_some(Fit::Intent((100 - 100 * common / union) as u8))
        })
        .min()
}

pub(super) fn app(query: &str, metadata: &str) -> Option<Fit> {
    metadata
        .split(|ch: char| !ch.is_alphanumeric())
        .filter_map(|word| {
            let intent = match word {
                "browser" | "firefox" | "chromium" | "chrome" | "brave" => "browser",
                "terminal" | "konsole" | "alacritty" | "kitty" | "wezterm" => "terminal",
                "mail" | "email" | "thunderbird" => "mail",
                _ => return None,
            };
            score(query, intent)
        })
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_rank_nearest_and_ignore_unknown_labels() {
        let examples = "browser=check my mail;mail=check mail;restart=check mail";
        let nearest = classify("check mail", "mail", examples).unwrap();
        assert!(nearest < classify("check mail", "browser", examples).unwrap());
        assert!(classify("check mail", "restart", examples).is_none());
        assert!(classify("mail only", "browser", examples).is_none());
        assert!(Fit::Anywhere < nearest && nearest < Fit::Typo);
    }
}
