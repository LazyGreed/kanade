use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::{LazyLock, OnceLock};

use super::Fit;

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const LABELS: &[&str] = &[
    "browser",
    "terminal",
    "mail",
    "displays",
    "appearance",
    "health",
    "dnd",
    "caffeine",
    "night light",
    "dimmer",
    "quieter",
];

type Words = HashMap<String, Vec<f32>>;
type Scores = HashMap<&'static str, Fit>;

static WORDS: OnceLock<Words> = OnceLock::new();
static START: LazyLock<()> = LazyLock::new(|| {
    if let Some(path) = std::env::var_os("KANADE_LAUNCHER_VECTORS") {
        let _ = std::thread::Builder::new().spawn(move || {
            if let Some(words) = load(Path::new(&path)) {
                let _ = WORDS.set(words);
            }
        });
    }
});

pub(super) fn score(query: &str, intent: &str) -> Option<Fit> {
    if !(3..=128).contains(&query.len()) {
        return None;
    }
    LazyLock::force(&START);
    let words = WORDS.get()?;
    thread_local! {
        static LAST: RefCell<(String, Scores)> = RefCell::default();
    }
    LAST.with_borrow_mut(|(previous, scores)| {
        if previous != query {
            query.clone_into(previous);
            *scores = rank(words, query);
        }
        scores.get(intent).copied()
    })
}

pub(super) fn assistant_label(query: &str) -> Option<&'static str> {
    LazyLock::force(&START);
    unique_label(WORDS.get()?, query)
}

fn unique_label(words: &Words, query: &str) -> Option<&'static str> {
    // Ordinary ranking skips unknown words. A plan must account for every word.
    if !query
        .split_whitespace()
        .all(|word| words.contains_key(word))
    {
        return None;
    }
    let scores = rank(words, query);
    let (&label, best) = scores.iter().min_by_key(|(_, score)| **score)?;
    (scores.values().filter(|score| *score == best).count() == 1).then_some(label)
}

fn load(path: &Path) -> Option<Words> {
    if !path.is_absolute() || !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAX_BYTES {
        return None;
    }
    parse(&text)
}

fn parse(text: &str) -> Option<Words> {
    let mut words = Words::new();
    let mut dimension = None;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let mut fields = line.split_whitespace();
        let word = fields.next()?;
        let values = fields
            .take(301)
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        if !(2..=300).contains(&values.len())
            || *dimension.get_or_insert(values.len()) != values.len()
        {
            return None;
        }
        if words.insert(word.to_owned(), normalize(values)?).is_some() {
            return None;
        }
    }
    if let Some((night, light)) = words.get("night").zip(words.get("light"))
        && let Some(anchor) = direction([night, light].into_iter())
    {
        words.insert("night light".into(), anchor);
    }
    (!words.is_empty()).then_some(words)
}

fn normalize(mut values: Vec<f32>) -> Option<Vec<f32>> {
    let length = values.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !length.is_finite() || length == 0.0 {
        return None;
    }
    for value in &mut values {
        *value /= length;
    }
    Some(values)
}

fn direction<'a>(mut values: impl Iterator<Item = &'a Vec<f32>>) -> Option<Vec<f32>> {
    let mut sum = values.next()?.clone();
    for vector in values {
        for (x, y) in sum.iter_mut().zip(vector) {
            *x += y;
        }
    }
    normalize(sum)
}

fn rank(words: &Words, query: &str) -> Scores {
    let mut scores = HashMap::new();
    let Some(query) = direction(query.split_whitespace().filter_map(|word| words.get(word))) else {
        return scores;
    };
    for &label in LABELS {
        if let Some(anchor) = words.get(label) {
            let cosine = query.iter().zip(anchor).map(|(a, b)| a * b).sum::<f32>();
            if cosine >= 0.8 {
                // Example distances run from 0 to 34.
                scores.insert(
                    label,
                    Fit::Intent(35 + ((1.0 - cosine) * 1000.0).round() as u8),
                );
            }
        }
    }
    scores
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_without_shared_words_and_only_known_labels() {
        let words = parse("browser 1 0\nterminal 0 1\nvoyage 0.98 0.02\nmail 0.9 0.4\nrestart 1 0")
            .unwrap();
        let scores = rank(&words, "voyage");
        assert_eq!(scores.len(), 2);
        assert!(scores["browser"] < scores["mail"]);
        assert!(Fit::Intent(34) < scores["browser"] && scores["mail"] < Fit::Typo);
        assert!(rank(&words, "unknown").is_empty());
    }

    #[test]
    fn combines_query_words_and_both_night_light_anchors() {
        let words = parse("night 1 0\nlight 0 1\nwarm 1 0\nglow 0 1").unwrap();
        assert!(rank(&words, "warm").is_empty());
        assert_eq!(rank(&words, "warm glow")["night light"], Fit::Intent(35));
    }

    #[test]
    fn assistant_requires_complete_vocabulary_and_an_unambiguous_match() {
        let words = parse("dimmer 1 0\nquieter 1 0\ndnd 0 1\nhush 0 1\nless 1 0").unwrap();
        assert_eq!(unique_label(&words, "hush"), Some("dnd"));
        assert_eq!(unique_label(&words, "hush restart"), None);
        assert_eq!(unique_label(&words, "less"), None);
    }

    #[test]
    fn rejects_invalid_files() {
        for text in [
            "",
            "browser 0 0",
            "browser NaN 1",
            "browser 1 inf",
            "browser 1 0\nmail 0 1 2",
            "browser 1 0\nmail broken",
            "mail 1 0\nmail 0 1",
        ] {
            assert!(parse(text).is_none());
        }
        assert!(load(Path::new("relative")).is_none());
        assert!(load(Path::new("/")).is_none());
        assert!(load(Path::new("/dev/null")).is_none());
        assert!(load(Path::new("/dev/null/missing")).is_none());
    }
}
