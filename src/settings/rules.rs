//! Editing `notifications.rules` from the Settings window: what each rule matches, the sound it
//! gives, and a rule added or changed by app. The file stays the one source: every change writes
//! the whole list back through the settings file, as any other setting does.

use toml::Value;

use crate::sources::notifications::rules::Rule;
use crate::sources::sound::Choice;

// how a rule's sound reads: the layer it leaves alone, none, or what it plays
pub fn sound(sound: Option<&Choice>) -> String {
    match sound {
        None => String::from("urgency"),
        Some(Choice::Default) => String::from("default"),
        Some(Choice::Off) => String::from("off"),
        Some(Choice::Sound(sound)) => sound.clone(),
    }
}

// what a rule matches, one line; one that matches every notification says so
pub fn summary(rule: &Rule) -> String {
    let mut parts = Vec::new();

    for (name, given) in [
        ("app", &rule.app),
        ("desktop", &rule.desktop_entry),
        ("category", &rule.category),
    ] {
        if let Some(given) = given {
            parts.push(format!("{name} {given}"));
        }
    }

    if let Some(summary) = &rule.summary {
        parts.push(format!("summary contains {summary}"));
    }

    if parts.is_empty() {
        String::from("any notification")
    } else {
        parts.join(" · ")
    }
}

// the sound rule `index` gives from `text`: empty leaves the urgency's, `default` the sound it
// would have, `off` none, and the rest a file or a theme name
pub fn set_sound(rules: &mut [Rule], index: usize, text: &str) -> Result<(), String> {
    let rule = rules.get_mut(index).ok_or("that rule is gone")?;
    let text = text.trim();

    rule.sound = if text.is_empty() || text.eq_ignore_ascii_case("urgency") {
        None
    } else if text.eq_ignore_ascii_case("default") {
        Some(Choice::Default)
    } else {
        Some(Choice::checked(text).map_err(str::to_owned)?)
    };

    Ok(())
}

// the rule for `app` gets `sound`, or one matching only that app is added: `app = sound`
pub fn add(rules: &mut Vec<Rule>, text: &str) -> Result<(), String> {
    let (app, sound) = text.split_once('=').ok_or("expected app = sound")?;
    let app = app.trim();

    if app.is_empty() {
        return Err(String::from("expected app = sound"));
    }

    let sound = match sound.trim() {
        text if text.eq_ignore_ascii_case("default") => Choice::Default,
        text => Choice::checked(text).map_err(str::to_owned)?,
    };

    match rules.iter_mut().find(|rule| {
        rule.app
            .as_deref()
            .is_some_and(|other| other.eq_ignore_ascii_case(app))
    }) {
        Some(rule) => rule.sound = Some(sound),
        None => rules.push(Rule {
            app: Some(app.to_owned()),
            sound: Some(sound),
            ..Rule::default()
        }),
    }

    Ok(())
}

// the list as the settings file writes it
pub fn value(rules: &[Rule]) -> Value {
    Value::Array(rules.iter().map(Rule::value).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(app: &str, sound: Option<Choice>) -> Rule {
        Rule {
            app: Some(app.to_owned()),
            sound,
            ..Rule::default()
        }
    }

    #[test]
    fn a_sound_reads_as_the_layer_it_gives() {
        assert_eq!(sound(None), "urgency");
        assert_eq!(sound(Some(&Choice::Default)), "default");
        assert_eq!(sound(Some(&Choice::Off)), "off");
        assert_eq!(sound(Some(&Choice::Sound("ding".into()))), "ding");
    }

    #[test]
    fn setting_a_sound_keeps_the_rest_of_the_rule() {
        let mut rules = vec![Rule {
            summary: Some(String::from("battery")),
            ..rule("Slack", None)
        }];

        set_sound(&mut rules, 0, "off").expect("a sound");
        assert_eq!(rules[0].sound, Some(Choice::Off));
        assert_eq!(rules[0].summary.as_deref(), Some("battery"));

        set_sound(&mut rules, 0, "").expect("no sound");
        assert_eq!(rules[0].sound, None);

        set_sound(&mut rules, 0, "off").expect("a sound");
        set_sound(&mut rules, 0, "urgency").expect("no sound");
        assert_eq!(rules[0].sound, None);

        assert!(set_sound(&mut rules, 1, "off").is_err());
        assert!(set_sound(&mut rules, 0, "not a sound name!").is_err());
    }

    #[test]
    fn adding_by_app_changes_the_rule_it_names() {
        let mut rules = vec![rule("Slack", None)];

        add(&mut rules, "slack = off").expect("a rule");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].sound, Some(Choice::Off));

        add(&mut rules, "Mail = ding").expect("a rule");
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[1].app.as_deref(), Some("Mail"));
        assert_eq!(rules[1].sound, Some(Choice::Sound("ding".into())));

        assert!(add(&mut rules, "Slack").is_err());
        assert!(add(&mut rules, " = off").is_err());
    }

    #[test]
    fn a_summary_names_what_a_rule_matches() {
        assert_eq!(summary(&Rule::default()), "any notification");
        assert_eq!(summary(&rule("Slack", None)), "app Slack");
    }
}
