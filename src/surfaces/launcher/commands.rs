/*
 * the Launcher exposes a closed table of static `kanade` argv, routed through the shell socket and
 * `Action::Run`. Rows require their Module enabled, match names only, and are not the gesture list.
 */

use std::time::Duration;

use crate::cli::{self, Call, Reply};
use crate::clock;
use crate::icon::Icon;
use crate::lock;
use crate::sources::{live, recents, recording, session};

use super::provider::{self, Action, Answer, Fit, LauncherProvider, Mark};

// the best an ordinary command fits: a name that is the query's is an app's or a destination's, which a
// generic alias like `record` must not outrank
const BEST: Fit = Fit::Prefix;

// the fewest letters a command takes, as a destination does: one would list rows for most words
const FROM: usize = 2;

// how long a verb of the table may take to answer; past `later::LATER`, so a slow source's word arrives
const PATIENCE: Duration = Duration::from_secs(6);

// what a row or an Activity says first when the verb was not run, and when it may have been
const NOT_RUN: &str = "Not run: ";
const NOT_CONFIRMED: &str = "Not confirmed, may have run: ";

// a failure's words are at most this long, as an Activity's detail is (`live::gesture`)
const WORDS: usize = 60;

// which verbs exist now: the Module that owns each is on and, for a radio, the machine has one
#[derive(Debug, Clone, Copy, Default)]
pub struct Commands {
    pub caffeine: bool,
    pub night_light: bool,
    pub focus: bool,
    pub notifications: bool,
    pub wifi: bool,
    pub bluetooth: bool,
    pub power: bool,
    pub capture: bool,
    pub session: bool,
    pub lock: bool,
    pub wallpaper: bool,
    pub dictation: bool,
    pub media: bool,
    pub timer: bool,
    pub clipboard: bool,
    pub weather: bool,
    pub audio: bool,
    pub brightness: bool,

    // how a recording stands, which the four recording rows follow
    pub recording: Rec,
}

// whether a recording runs, for the rows that start, pause, resume or stop it
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Rec {
    #[default]
    Idle,

    Running {
        pausable: bool,
    },

    Paused,
}

// the flag of `Commands` a row needs
#[derive(Debug, Clone, Copy)]
enum Gate {
    Caffeine,
    NightLight,
    Focus,
    Notifications,
    Wifi,
    Bluetooth,
    Power,
    Capture,
    Session,
    Lock,
    Wallpaper,
    Dictation,
    Media,
    Timer,
    Clipboard,
    Weather,
    Audio,
    Brightness,
}

struct Command {
    gate: Gate,
    icon: Icon,
    title: &'static str,
    detail: &'static str,

    // lowercase names it is found by besides its title; none is another command's
    aliases: &'static [&'static str],

    // what pressing it runs, parsed by `cli::parse` as any verb is
    verb: &'static [&'static str],
}

const TABLE: &[Command] = &[
    Command {
        gate: Gate::Caffeine,
        icon: Icon::Cup,
        title: "Toggle Caffeine",
        detail: "Keep the session awake",
        aliases: &["caffeine", "awake", "keep awake", "coffee"],
        verb: &["caffeine", "toggle"],
    },
    Command {
        gate: Gate::NightLight,
        icon: Icon::Sunset,
        title: "Toggle Night Light",
        detail: "Warm the screen",
        aliases: &["night light", "night-light", "nightlight", "blue light"],
        verb: &["night-light", "toggle"],
    },
    Command {
        gate: Gate::Focus,
        icon: Icon::Focus,
        title: "Toggle Focus",
        detail: "Do Not Disturb, caffeine and night light together",
        aliases: &["focus", "focus mode"],
        verb: &["focus", "toggle"],
    },
    Command {
        gate: Gate::Notifications,
        icon: Icon::Moon,
        title: "Toggle Do Not Disturb",
        detail: "Quiet notifications",
        aliases: &["do not disturb", "dnd", "silence notifications"],
        verb: &["notifications", "dnd", "toggle"],
    },
    Command {
        gate: Gate::Wifi,
        icon: Icon::Wifi,
        title: "Toggle Wi-Fi",
        detail: "Turn the Wi-Fi radio on or off",
        aliases: &["wifi", "wi-fi", "wireless"],
        verb: &["wifi", "toggle"],
    },
    Command {
        gate: Gate::Bluetooth,
        icon: Icon::Bluetooth,
        title: "Toggle Bluetooth",
        detail: "Turn the Bluetooth radio on or off",
        aliases: &["bluetooth", "bt"],
        verb: &["bluetooth", "toggle"],
    },
    Command {
        gate: Gate::Power,
        icon: Icon::Bolt,
        title: "Switch Power Profile",
        detail: "The next profile the machine has",
        aliases: &[
            "power profile",
            "power-profile",
            "performance",
            "power saver",
        ],
        verb: &["power-profile", "cycle"],
    },
    Command {
        gate: Gate::Capture,
        icon: Icon::Capture,
        title: "Screenshot Area",
        detail: "Pick an area to save",
        aliases: &["screenshot area", "area screenshot", "region"],
        verb: &["capture", "screenshot", "area"],
    },
    Command {
        gate: Gate::Capture,
        icon: Icon::Capture,
        title: "Screenshot Window",
        detail: "Save a window",
        aliases: &["screenshot window", "window screenshot"],
        verb: &["capture", "screenshot", "window"],
    },
    Command {
        gate: Gate::Capture,
        icon: Icon::Capture,
        title: "Screenshot Screen",
        detail: "Save the whole screen",
        aliases: &["screenshot screen", "screenshot output", "fullscreen"],
        verb: &["capture", "screenshot", "output"],
    },
    Command {
        gate: Gate::Capture,
        icon: Icon::Camera,
        title: "Start Recording",
        detail: "Record the screen",
        aliases: &["record", "record screen", "screen recording"],
        verb: &["capture", "record", "start"],
    },
    Command {
        gate: Gate::Capture,
        icon: Icon::Camera,
        title: "Record Area",
        detail: "Pick an area to record",
        aliases: &["record area", "area recording", "region recording"],
        verb: &["capture", "record", "start", "area"],
    },
    Command {
        gate: Gate::Capture,
        icon: Icon::Camera,
        title: "Record Window",
        detail: "Record the focused window",
        aliases: &["record window", "window recording"],
        verb: &["capture", "record", "start", "window"],
    },
    Command {
        gate: Gate::Capture,
        icon: Icon::Pause,
        title: "Pause Recording",
        detail: "Pause the screen recording",
        aliases: &["pause recording", "pause record"],
        verb: &["capture", "record", "pause"],
    },
    Command {
        gate: Gate::Capture,
        icon: Icon::Camera,
        title: "Resume Recording",
        detail: "Go on with the paused recording",
        aliases: &["resume recording", "resume record"],
        verb: &["capture", "record", "resume"],
    },
    Command {
        gate: Gate::Capture,
        icon: Icon::Camera,
        title: "Stop Recording",
        detail: "End the screen recording",
        aliases: &["stop recording", "stop record"],
        verb: &["capture", "record", "stop"],
    },
    Command {
        gate: Gate::Session,
        icon: Icon::Restart,
        title: "Restart",
        detail: "Start a 60-second countdown to restart",
        aliases: &["reboot"],
        verb: &["session", "reboot"],
    },
    Command {
        gate: Gate::Session,
        icon: Icon::Power,
        title: "Power Off",
        detail: "Start a 60-second countdown to shut down",
        aliases: &["shutdown", "shut down", "poweroff"],
        verb: &["session", "poweroff"],
    },
    Command {
        gate: Gate::Session,
        icon: Icon::LogOut,
        title: "Log Out",
        detail: "Start a 60-second countdown to log out",
        aliases: &["logout", "sign out"],
        verb: &["session", "logout"],
    },
    Command {
        gate: Gate::Session,
        icon: Icon::Moon,
        title: "Sleep",
        detail: "Suspend immediately",
        aliases: &["suspend"],
        verb: &["session", "suspend"],
    },
    Command {
        gate: Gate::Lock,
        icon: Icon::Lock,
        title: "Lock Screen",
        detail: "Lock the screen immediately",
        aliases: &["lock", "lock session"],
        verb: &["lock"],
    },
    Command {
        gate: Gate::Wallpaper,
        icon: Icon::Picture,
        title: "Shuffle Wallpaper",
        detail: "Set a random wallpaper",
        aliases: &["shuffle", "random wallpaper", "new wallpaper"],
        verb: &["wallpaper", "shuffle"],
    },
    /*
     * a row because the user types its name; the key and the consent it needs are still asked for
     * by `kanade dictate key|consent` in a terminal, so a press without them is refused
     */
    Command {
        gate: Gate::Dictation,
        icon: Icon::Microphone,
        title: "Toggle Dictation",
        detail: "Speech to text through the Gemini API",
        aliases: &["dictate", "dictation", "voice typing", "speech to text"],
        verb: &["dictate", "toggle"],
    },
    Command {
        gate: Gate::Media,
        icon: Icon::Play,
        title: "Toggle Playback",
        detail: "Play or pause current media",
        aliases: &["play", "play-pause", "media play", "playback"],
        verb: &["media", "play-pause"],
    },
    Command {
        gate: Gate::Media,
        icon: Icon::Next,
        title: "Next Track",
        detail: "Skip to next track",
        aliases: &["next track", "skip track", "next"],
        verb: &["media", "next"],
    },
    Command {
        gate: Gate::Media,
        icon: Icon::Previous,
        title: "Previous Track",
        detail: "Back to previous track",
        aliases: &["previous track", "prev track", "previous", "prev"],
        verb: &["media", "previous"],
    },
    Command {
        gate: Gate::Timer,
        icon: Icon::Stopwatch,
        title: "Start Pomodoro",
        detail: "Start a 25-minute pomodoro timer",
        aliases: &["pomodoro", "timer pomodoro", "focus timer"],
        verb: &["timer", "pomodoro"],
    },
    Command {
        gate: Gate::Timer,
        icon: Icon::Pause,
        title: "Pause Timer",
        detail: "Pause the running timer",
        aliases: &["pause timer", "timer pause"],
        verb: &["timer", "pause"],
    },
    Command {
        gate: Gate::Timer,
        icon: Icon::Play,
        title: "Resume Timer",
        detail: "Resume the paused timer",
        aliases: &["resume timer", "timer resume"],
        verb: &["timer", "resume"],
    },
    Command {
        gate: Gate::Timer,
        icon: Icon::Dismiss,
        title: "Cancel Timer",
        detail: "Cancel the running or paused timer",
        aliases: &["cancel timer", "stop timer", "timer cancel"],
        verb: &["timer", "cancel"],
    },
    Command {
        gate: Gate::Notifications,
        icon: Icon::Dismiss,
        title: "Clear Notifications",
        detail: "Dismiss all notifications",
        aliases: &[
            "clear notifications",
            "dismiss notifications",
            "dismiss all",
        ],
        verb: &["notifications", "clear"],
    },
    Command {
        gate: Gate::Clipboard,
        icon: Icon::Clipboard,
        title: "Clear Clipboard History",
        detail: "Clear unpinned clipboard items",
        aliases: &["clear clipboard", "empty clipboard", "clipboard clear"],
        verb: &["clipboard", "clear"],
    },
    Command {
        gate: Gate::Weather,
        icon: Icon::Sun,
        title: "Refresh Weather",
        detail: "Fetch latest weather forecast",
        aliases: &["refresh weather", "weather refresh", "update weather"],
        verb: &["weather", "refresh"],
    },
    Command {
        gate: Gate::Audio,
        icon: Icon::SpeakerMuted,
        title: "Mute Audio",
        detail: "Toggle speaker mute",
        aliases: &[
            "mute",
            "unmute",
            "toggle mute",
            "mute audio",
            "mute speaker",
        ],
        verb: &["volume", "mute", "toggle"],
    },
    Command {
        gate: Gate::Audio,
        icon: Icon::Speaker(66),
        title: "Volume Up",
        detail: "Louder by 5%",
        aliases: &["volume up", "louder", "increase volume"],
        verb: &["volume", "up"],
    },
    Command {
        gate: Gate::Audio,
        icon: Icon::Speaker(66),
        title: "Volume Down",
        detail: "Quieter by 5%",
        aliases: &["volume down", "quieter", "decrease volume"],
        verb: &["volume", "down"],
    },
    Command {
        gate: Gate::Brightness,
        icon: Icon::Sun,
        title: "Brightness Up",
        detail: "Brighter by 5%",
        aliases: &["brightness up", "brighter", "increase brightness"],
        verb: &["brightness", "up"],
    },
    Command {
        gate: Gate::Brightness,
        icon: Icon::Sun,
        title: "Brightness Down",
        detail: "Dimmer by 5%",
        aliases: &["brightness down", "dimmer", "decrease brightness"],
        verb: &["brightness", "down"],
    },
    Command {
        gate: Gate::Audio,
        icon: Icon::MicrophoneMuted,
        title: "Toggle Microphone Mute",
        detail: "Mute or unmute microphone",
        aliases: &["mute mic", "unmute mic", "mic mute", "microphone mute"],
        verb: &["volume", "mic-mute", "toggle"],
    },
];

type Verb = &'static [&'static str];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Chain(Vec<Verb>);

impl Chain {
    pub(super) fn titles(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.0.iter().map(|verb| title(verb))
    }

    pub(super) fn run(&self) -> Result<(), String> {
        self.execute(
            || super::commands(crate::config::get().launcher_commands, Rec::Idle),
            dispatch,
        )
    }

    fn execute(
        &self,
        enabled: impl Fn() -> Commands,
        mut send: impl FnMut(Verb) -> Result<(), String>,
    ) -> Result<(), String> {
        let current = enabled();
        if !self.0.iter().all(|verb| current.chainable(verb)) {
            return Err(not_run("a step is disabled"));
        }
        for (index, &verb) in self.0.iter().enumerate() {
            if !enabled().chainable(verb) {
                return Err(format!("Step {} disabled", index + 1));
            }
            send(verb).map_err(|why| format!("Step {}: {why}", index + 1))?;
        }
        Ok(())
    }
}

fn named(name: &str) -> Option<&'static Command> {
    TABLE.iter().find(|command| {
        name.eq_ignore_ascii_case(command.title)
            || command
                .aliases
                .iter()
                .any(|alias| name.eq_ignore_ascii_case(alias))
    })
}

fn valid_request(term: &str) -> bool {
    (1..=128).contains(&term.len())
        && term
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-'))
}

// Never reinterpret a disabled command or salvage part of a rejected chain.
pub(super) fn model_candidate(term: &str) -> bool {
    valid_request(term)
        && term.len() >= 3
        && term.chars().any(char::is_alphabetic)
        && !term
            .split_whitespace()
            .any(|word| word.eq_ignore_ascii_case("then"))
        && named(term).is_none()
        && super::intent::assistant_label(&term.to_lowercase()).is_none()
}

impl Commands {
    fn chainable(&self, verb: Verb) -> bool {
        matches!(
            verb,
            ["notifications", "dnd", "toggle"]
                | ["caffeine" | "night-light", "toggle"]
                | ["volume" | "brightness", "up" | "down"]
        ) && TABLE
            .iter()
            .any(|command| command.verb == verb && self.offers(command.gate))
    }

    pub(super) fn chain(&self, term: &str) -> Option<Answer> {
        if term.len() > 128 {
            return None;
        }
        self.plan(term.split('+'), false)
    }

    pub(super) fn assistant(&self, term: &str) -> Option<Answer> {
        if !valid_request(term) {
            return None;
        }
        let phrase = term.to_lowercase();
        self.plan(phrase.split(" then "), true).or_else(|| {
            let label = super::intent::model::label(term)?;
            self.plan(std::iter::once(label), true)
        })
    }

    fn plan<'a>(&self, parts: impl Iterator<Item = &'a str>, assistant: bool) -> Option<Answer> {
        let mut steps = Vec::new();
        for step in parts {
            let step = step.trim();
            if steps.len() == 4 || step.is_empty() {
                return None;
            }
            let command = match named(step) {
                Some(command) => command,
                None if assistant && !step.split_whitespace().any(|word| word == "then") => {
                    named(super::intent::assistant_label(step)?)?
                }
                None => return None,
            };
            if !self.chainable(command.verb) {
                return None;
            }
            steps.push(command.verb);
        }
        if steps.is_empty() || (!assistant && steps.len() < 2) {
            return None;
        }
        let chain = Chain(steps);
        Some(Answer {
            fit: Fit::Answer,
            filler: false,
            title: if assistant {
                String::from("Local assistant")
            } else {
                format!("Run {} steps", chain.0.len())
            },
            detail: chain.titles().collect::<Vec<_>>().join(" → "),
            mark: Mark::Icon(Icon::Sliders),
            action: Action::Chain(chain),
        })
    }

    fn offers(&self, gate: Gate) -> bool {
        match gate {
            Gate::Caffeine => self.caffeine,
            Gate::NightLight => self.night_light,
            Gate::Focus => self.focus,
            Gate::Notifications => self.notifications,
            Gate::Wifi => self.wifi,
            Gate::Bluetooth => self.bluetooth,
            Gate::Power => self.power,
            Gate::Capture => self.capture,
            Gate::Session => self.session,
            Gate::Lock => self.lock,
            Gate::Wallpaper => self.wallpaper,
            Gate::Dictation => self.dictation,
            Gate::Media => self.media,
            Gate::Timer => self.timer,
            Gate::Clipboard => self.clipboard,
            Gate::Weather => self.weather,
            Gate::Audio => self.audio,
            Gate::Brightness => self.brightness,
        }
    }

    // whether a recording row fits how the recording stands; every other row always does
    fn suits(&self, verb: &[&str]) -> bool {
        match verb {
            ["capture", "record", "start", ..] => self.recording == Rec::Idle,
            ["capture", "record", "pause"] => self.recording == Rec::Running { pausable: true },
            ["capture", "record", "resume"] => self.recording == Rec::Paused,
            ["capture", "record", "stop"] => self.recording != Rec::Idle,
            _ => true,
        }
    }
}

impl LauncherProvider for Commands {
    /*
     * by name within a fit; nothing for a query of one letter or none. A
     * query that ran a verb before lifts it again while it is remembered, then the higher score.
     * An empty query lists ordinary commands, each as a Prefix
     */
    fn find(&self, query: &str) -> Vec<Answer> {
        self.matching(query, FROM, true)
    }
}

/*
 * the commands `?` lists: every one that fits, from a single letter, since no other provider
 * answers after the `?`. A typo is not a fit here: the mode lists by name
 */
impl Commands {
    pub fn find_any(&self, query: &str) -> Vec<Answer> {
        self.matching(query, 1, false)
    }
}

impl Commands {
    /*
     * the commands whose name fits `query`; nothing below `from` letters, and the empty query
     * lists ordinary commands. `typo` admits a name a typo away, for the ordinary search only
     */
    fn matching(&self, query: &str, from: usize, typo: bool) -> Vec<Answer> {
        if !query.is_empty() && query.chars().count() < from {
            return Vec::new();
        }

        let query = query.to_lowercase();
        let now = clock::unix_seconds();

        recents::with(|usage| {
            let mut answers: Vec<(u8, f64, Answer)> = TABLE
                .iter()
                .filter(|command| self.offers(command.gate) && self.suits(command.verb))
                .filter_map(|command| {
                    let title = command.title.to_lowercase();
                    let mut names = command.aliases.iter().copied().chain([title.as_str()]);
                    // Never let a partial match or a recent pick end or interrupt a session.
                    let fit = if matches!(command.gate, Gate::Session | Gate::Lock) {
                        names.any(|name| name == query).then_some(Fit::Answer)?
                    } else {
                        names
                            .filter_map(|name| {
                                if typo {
                                    provider::fit_or_typo(&query, name)
                                } else {
                                    provider::fit(&query, name)
                                }
                            })
                            .chain(match command.verb {
                                ["notifications", "dnd", "toggle"] => {
                                    super::intent::score(&query, "dnd")
                                }
                                ["night-light", "toggle"] => {
                                    super::intent::score(&query, "night light")
                                }
                                ["caffeine", "toggle"] => super::intent::score(&query, "caffeine"),
                                ["brightness", "down"] => super::intent::score(&query, "dimmer"),
                                ["volume", "down"] => super::intent::score(&query, "quieter"),
                                _ => None,
                            })
                            .min()?
                            .max(BEST)
                    };
                    let key = recents::command(command.verb);

                    Some((
                        usage.learned(&key, &query, now),
                        usage.score(&key, now),
                        Answer {
                            fit,
                            filler: false,
                            title: command.title.to_owned(),
                            detail: command.detail.to_owned(),
                            mark: Mark::Icon(command.icon),
                            action: Action::Run(command.verb),
                        },
                    ))
                })
                .collect();

            // stable, so the rest stay in the table's order
            answers.sort_by(|left, right| right.0.cmp(&left.0).then(right.1.total_cmp(&left.1)));

            answers.into_iter().map(|(.., answer)| answer).collect()
        })
    }
}

// the title of the row running `verb`, for an Activity that has to name it
pub fn title(verb: &[&str]) -> &'static str {
    TABLE
        .iter()
        .find(|command| command.verb == verb)
        .map_or("Command", |command| command.title)
}

/*
 * whether `verb` would catch the island in what it takes: a screenshot or a recording started. It
 * runs once the island is gone (`surfaces::capture::CLEAR`), when no row is left to say it failed
 */
pub fn clears_island(verb: &[&str]) -> bool {
    matches!(
        verb,
        ["capture", "screenshot", _] | ["capture", "record", "start", ..]
    )
}

// the first line of `why` after `prefix`, the whole kept to `WORDS` with the prefix intact
fn worded(prefix: &str, why: &str) -> String {
    let why = why.lines().next().unwrap_or_default();

    let room = WORDS.saturating_sub(prefix.chars().count());

    format!("{prefix}{}", why.chars().take(room).collect::<String>())
}

// the words for a verb that was not run
pub fn not_run(why: &str) -> String {
    worded(NOT_RUN, why)
}

/*
 * how a call went, in the words a row or an Activity shows: nothing for done; "Not run" for a
 * refusal or no shell, which did nothing; "Not confirmed" for an unclear answer or one that did not
 * come in time, as the verb may have run, so no one is invited to press it again blindly
 */
pub fn outcome(called: Result<Reply, String>) -> Result<(), String> {
    match called {
        Ok(Reply::Done(_)) => Ok(()),
        Ok(Reply::Refused(why)) => Err(not_run(&why)),
        Ok(Reply::Unknown(why)) => Err(worded(NOT_CONFIRMED, &why)),
        Err(why) if why == cli::NO_SHELL => Err(not_run(&why)),
        Err(why) => Err(worded(NOT_CONFIRMED, &why)),
    }
}

/*
 * runs the verb of a row through the shell's own socket and waits for its answer (call it off the
 * view thread). Not while the session is locked, as a gesture does not
 */
pub fn dispatch(verb: &'static [&'static str]) -> Result<(), String> {
    if denied(verb) {
        return Err(not_run("not a verb the Launcher runs"));
    }

    if lock::holds() {
        return Err(not_run("the session is locked"));
    }

    let words: Vec<String> = verb.iter().map(|word| (*word).to_owned()).collect();
    let result = outcome(cli::call_within(&words, PATIENCE));

    if let Err(why) = &result {
        eprintln!("launcher: {verb:?}: {why}");
    }

    result
}

/*
 * Exclude verbs that type into windows, run programs, bypass a session countdown, wait for
 * input or record the mic.
 */
pub fn denied(words: &[&str]) -> bool {
    let Ok((_, call)) = cli::parse(words) else {
        return true;
    };

    match call {
        Call::Session(
            session::Request::Reboot { now: true }
            | session::Request::PowerOff { now: true }
            | session::Request::LogOut { now: true },
        )
        | Call::Ui(_)
        | Call::Live(live::Request::Run { .. })
        | Call::Dmenu(_)
        | Call::Gesture(_)
        | Call::PickColor => true,
        Call::Record(recording::Request::Start(start)) => start.audio.has_mic(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::surfaces::launcher::provider::Fit;

    fn all() -> Commands {
        Commands {
            caffeine: true,
            night_light: true,
            focus: true,
            notifications: true,
            wifi: true,
            bluetooth: true,
            power: true,
            capture: true,
            session: true,
            lock: true,
            wallpaper: true,
            dictation: true,
            media: true,
            timer: true,
            clipboard: true,
            weather: true,
            audio: true,
            brightness: true,
            recording: Rec::Idle,
        }
    }

    #[test]
    fn model_only_handles_unknown_single_actions_and_keeps_review() {
        assert!(model_candidate("soften audio please"));
        for term in [
            "",
            "dnd",
            "Quiet time",
            "restart",
            "dnd THEN restart",
            "$(id)",
            &"a".repeat(129),
        ] {
            assert!(!model_candidate(term), "{term}");
        }
        let label = crate::surfaces::launcher::intent::model::parse(b"quieter\n").unwrap();
        let plan = |commands: Commands| commands.plan(std::iter::once(label), true);
        let answer = plan(all()).unwrap();
        assert_eq!(answer.detail, "Volume Down");
        assert!(answer.action.needs_review());
        assert!(plan(Commands::default()).is_none());
    }

    #[test]
    fn assistant_reviews_every_step_or_rejects_the_request() {
        let commands = all();
        let answer = commands
            .assistant("Quiet time THEN dim the screen")
            .unwrap();
        assert_eq!(answer.detail, "Toggle Do Not Disturb → Brightness Down");
        assert!(answer.action.needs_review());
        let panel = crate::surfaces::launcher::actions::of(&answer, &[], &[]);
        assert!(panel.offers[0].label.starts_with("Confirm"));
        assert_eq!(panel.offers[2].label, "2. Brightness Down");
        assert!(
            commands
                .assistant("prevent sleep")
                .unwrap()
                .action
                .needs_review()
        );
        assert!(Commands::default().assistant("quiet time").is_none());
        for request in [
            "",
            "dnd then",
            "quiet time then restart",
            "dnd then $(id)",
            "dnd then dimmer then quieter then caffeine then louder",
            &"a".repeat(129),
        ] {
            assert!(commands.assistant(request).is_none(), "{request}");
        }
    }

    #[test]
    fn chains_preview_only_enabled_steps_and_stop_on_uncertain_results() {
        let commands = all();
        for term in [
            "",
            "dnd",
            "dnd +",
            "dnd + + louder",
            "dnd + restart",
            "dnd + clear clipboard",
            "dnd + $(id)",
            "dnd + quiet time",
            "dnd + louder + louder + louder + louder",
        ] {
            assert!(commands.chain(term).is_none(), "{term}");
        }
        let disabled = Commands {
            brightness: false,
            ..commands
        };
        assert!(disabled.chain("dnd + dimmer").is_none());
        let answer = commands.chain("DND + dimmer + quieter + caffeine").unwrap();
        assert!(answer.action.needs_review());
        let panel = crate::surfaces::launcher::actions::of(&answer, &[], &[]);
        assert_eq!(panel.offers.len(), 5);
        assert!(panel.offers[0].act.is_some());
        assert!(panel.offers[1..].iter().all(|offer| offer.act.is_none()));
        assert_eq!(panel.offers[2].label, "2. Brightness Down");
        let Action::Chain(chain) = answer.action else {
            panic!()
        };
        assert!(chain.execute(|| disabled, |_| panic!()).is_err());
        let mut sent = Vec::new();
        let failure = chain.execute(
            || commands,
            |verb| {
                sent.push(verb);
                if sent.len() == 2 {
                    Err("Not confirmed".into())
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(
            sent,
            [
                &["notifications", "dnd", "toggle"][..],
                &["brightness", "down"][..]
            ]
        );
        assert_eq!(failure.unwrap_err(), "Step 2: Not confirmed");
    }

    #[test]
    fn every_verb_parses_and_none_is_denied() {
        for command in TABLE {
            assert!(
                cli::parse(command.verb).is_ok(),
                "{:?} does not parse",
                command.verb
            );
            assert!(!denied(command.verb), "{:?} is denied", command.verb);
        }
    }

    // what the CLI has that a Launcher never runs
    #[test]
    fn the_deny_set_holds() {
        for words in [
            &["ui", "describe"][..],
            &["activity", "run", "b", "Build", "--", "make"],
            &["session", "logout", "now"],
            &["session", "logout", "--now"],
            &["session", "reboot", "now"],
            &["session", "reboot", "--now"],
            &["session", "poweroff", "now"],
            &["session", "poweroff", "--now"],
            &["dmenu"],
            &["gesture"],
            &["capture", "color"],
            &["capture", "record", "start", "mic"],
            &["capture", "record", "start", "area", "mic"],
            &["capture", "record", "start", "window", "mic"],
            &["capture", "record", "start", "both"],
            &["capture", "record", "start", "area", "both"],
            &["capture", "record", "start", "window", "both"],
            &["capture", "record", "start", "mix"],
            &["capture", "record", "start", "area", "mix"],
            &["capture", "record", "start", "window", "mix"],
            &["not-a-verb"],
        ] {
            assert!(denied(words), "{words:?}");
        }
    }

    #[test]
    fn no_alias_is_two_commands() {
        let mut seen = HashSet::new();

        for command in TABLE {
            for alias in command.aliases {
                assert_eq!(*alias, alias.to_lowercase(), "{alias}");
                assert!(seen.insert(*alias), "{alias} names two commands");
            }
        }
    }

    #[test]
    fn a_row_needs_its_module() {
        assert!(Commands::default().find("caffeine").is_empty());

        let only = Commands {
            caffeine: true,
            ..Commands::default()
        };

        assert_eq!(only.find("caffeine").len(), 1);
        assert!(only.find("wifi").is_empty());
        assert!(!all().find("caffeine").is_empty());
    }

    #[test]
    fn the_recording_rows_follow_how_it_stands() {
        let titles = |recording| -> Vec<String> {
            Commands { recording, ..all() }
                .find("recording")
                .into_iter()
                .map(|answer| answer.title)
                .collect()
        };

        assert!(titles(Rec::Idle).contains(&String::from("Start Recording")));
        assert!(!titles(Rec::Idle).contains(&String::from("Stop Recording")));
        assert!(!titles(Rec::Idle).contains(&String::from("Pause Recording")));
        assert!(titles(Rec::Running { pausable: true }).contains(&String::from("Pause Recording")));
        assert!(
            !titles(Rec::Running { pausable: false }).contains(&String::from("Pause Recording"))
        );
        assert!(titles(Rec::Running { pausable: false }).contains(&String::from("Stop Recording")));
        assert!(titles(Rec::Paused).contains(&String::from("Resume Recording")));
        assert!(!titles(Rec::Paused).contains(&String::from("Start Recording")));
    }

    #[test]
    fn session_actions_require_their_module_and_a_complete_name() {
        let session = Commands {
            session: true,
            ..Default::default()
        };
        let lock = Commands {
            lock: true,
            ..Default::default()
        };
        assert!(session.find("lock").is_empty());
        for name in ["restart", "shutdown", "logout", "sleep"] {
            assert!(lock.find(name).is_empty());
        }
        for query in [
            "",
            "re",
            "rebot",
            "reboot now",
            "reboot --now",
            "shut",
            "log",
            "sle",
            "loc",
            "locke",
        ] {
            for provider in [session, lock] {
                assert!(provider.find(query).is_empty(), "{query}");
                assert!(provider.find_any(query).is_empty(), "?{query}");
            }
        }
    }

    #[test]
    fn no_row_for_a_short_query() {
        assert!(all().find("c").is_empty());

        let empty = all().find("");
        assert!(!empty.is_empty());
        assert!(
            empty.iter().all(|answer| answer.fit == Fit::Prefix),
            "every command lists as a Prefix"
        );
    }

    // a destination of the same name comes first
    #[test]
    fn a_tie_ranks_after_the_destinations() {
        use crate::surfaces::launcher::destinations::Destinations;

        let destinations = Destinations {
            wifi: true,
            ..Destinations::default()
        };
        let wifi = Commands {
            wifi: true,
            ..Commands::default()
        };

        let ranked = provider::ranked(&[&destinations, &wifi], "wifi");

        assert_eq!(ranked.len(), 2);
        assert!(matches!(ranked[0].action, Action::Open(_)));
        assert!(matches!(ranked[1].action, Action::Run(_)));
        assert_eq!(ranked[0].fit, Fit::Exact);
        assert_eq!(ranked[1].fit, Fit::Prefix);
    }

    // an exact app or destination name leads, however generic a command's alias
    #[test]
    fn ordinary_commands_fit_at_most_as_a_prefix() {
        for command in TABLE {
            if matches!(command.gate, Gate::Session | Gate::Lock) {
                continue;
            }
            for name in command.aliases.iter().copied().chain([command.title]) {
                // a recording row shows only in the state it fits
                let found: Vec<Answer> = [Rec::Idle, Rec::Running { pausable: true }, Rec::Paused]
                    .into_iter()
                    .flat_map(|recording| Commands { recording, ..all() }.find(name))
                    .collect();
                let row = found
                    .iter()
                    .find(|answer| answer.title == command.title)
                    .expect(name);

                assert!(row.fit >= Fit::Prefix, "{name}");
            }
        }
    }

    // a verb that may have run never reads as not run, whatever the reason's length
    #[test]
    fn an_unclear_answer_does_not_say_not_run() {
        let long = "x".repeat(200);

        for called in [
            Ok(Reply::Unknown(long.clone())),
            Err(long.clone()),
            Err(String::from("did not answer within 6s")),
        ] {
            let said = outcome(called).unwrap_err();

            assert!(said.starts_with(NOT_CONFIRMED), "{said}");
            assert!(said.chars().count() <= WORDS);
        }

        for called in [
            Ok(Reply::Refused(format!("module caffeine is off\n{long}"))),
            Err(String::from(cli::NO_SHELL)),
        ] {
            let said = outcome(called).unwrap_err();

            assert!(said.starts_with(NOT_RUN), "{said}");
            assert!(!said.contains('\n'));
            assert!(said.chars().count() <= WORDS);
        }

        assert_eq!(outcome(Ok(Reply::Done(String::new()))), Ok(()));
    }
}
