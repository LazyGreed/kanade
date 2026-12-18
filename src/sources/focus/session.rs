use std::collections::VecDeque;
use std::sync::{Mutex, Once, mpsc};
use std::time::{Duration, Instant};

use kanade_runtime::{
    MutexExt,
    service::{self, Service},
};

use super::{HELD, Quiet, SessionProfile, engage, release, turns_off};
use crate::config::{self, Focus, Pomodoro};
use crate::island::activity::{
    Activity, Countdown, Detail, Id, Interrupt, Kind, Lifetime, Phase, Priority, Round, Scope,
};
use crate::island::service::IslandService;
use crate::look::Profile;
use crate::modules;
use crate::sources::{
    caffeine, compositor, night_light,
    niri::{self, Niri},
    notifications,
    privacy::Privacy,
    timer,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Schedule {
    Single(Duration),
    Pomodoro(timer::Lengths),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    schedule: Schedule,
    workspace: Option<u32>,
    profile: Option<Profile>,
}

impl Plan {
    pub(super) fn parse(args: &[&str]) -> Option<Self> {
        let (positional, flags) = args.split_at(
            args.iter()
                .position(|s| s.starts_with("--"))
                .unwrap_or(args.len()),
        );
        let schedule = match positional {
            ["start", length] => Schedule::Single(timer::duration(length)?),
            ["pomodoro", lengths @ ..] => Schedule::Pomodoro(timer::lengths(lengths)?),
            _ => return None,
        };
        let mut plan = Self {
            schedule,
            workspace: None,
            profile: None,
        };
        for flag in flags.chunks(2) {
            match flag {
                ["--workspace", index] if plan.workspace.is_none() => {
                    plan.workspace = Some(index.parse::<u32>().ok().filter(|i| *i > 0)?);
                }
                ["--profile", name] if plan.profile.is_none() && Profile::NAMES.contains(name) => {
                    plan.profile = Some(Profile::named(name));
                }
                _ => return None,
            }
        }
        Some(plan)
    }
}

#[derive(Clone, Copy)]
struct Period {
    clock: Countdown,
    round: Round,
}

impl Schedule {
    fn periods(self, defaults: Pomodoro, now: Instant) -> VecDeque<Period> {
        let mut periods = VecDeque::new();
        let mut start = now;
        let mut push = |phase, round, rounds, length| {
            let clock = Countdown::new(length, start);
            periods.push_back(Period {
                clock,
                round: Round {
                    phase,
                    round,
                    rounds,
                },
            });
            start = clock.ends;
        };
        match self {
            Self::Single(length) => push(Phase::Focus, 1, 1, length),
            Self::Pomodoro(lengths) => {
                let minutes = |n: u32| Duration::from_secs(u64::from(n) * 60);
                let rounds = lengths.rounds.unwrap_or(defaults.rounds);
                for round in 1..=rounds {
                    push(
                        Phase::Focus,
                        round,
                        rounds,
                        lengths.work.unwrap_or(minutes(defaults.work)),
                    );
                    if round == rounds {
                        push(
                            Phase::LongBreak,
                            round,
                            rounds,
                            lengths.long.unwrap_or(minutes(defaults.long)),
                        );
                    } else {
                        push(
                            Phase::Break,
                            round,
                            rounds,
                            lengths.short.unwrap_or(minutes(defaults.short)),
                        );
                    }
                }
            }
        }
        periods
    }
}

// Ignore stale wakes after cancellation and skip elapsed phases after a delayed draw.
fn expired(periods: &mut VecDeque<Period>, now: Instant) -> bool {
    let count = periods.len();
    while periods.front().is_some_and(|p| p.clock.ends <= now) {
        periods.pop_front();
    }
    periods.len() != count
}

// Only switches we just restored are candidates for the next work period.
struct Resume {
    dnd: Option<u64>,
    caffeine: bool,
    night_light: Option<u64>,
}

impl Resume {
    fn filter(&self, mut wanted: Focus, dnd: u64, light: u64) -> Focus {
        wanted.dnd &= self.dnd == Some(dnd);
        wanted.caffeine &= self.caffeine;
        wanted.night_light &= self.night_light == Some(light);
        wanted
    }
}

struct Session {
    periods: VecDeque<Period>,
    owns_focus: bool,
    resume: Option<Resume>,
    profile: Option<Profile>,
    // Dropping the sender wakes the sleeping thread immediately on cancellation.
    _cancel: mpsc::Sender<()>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

impl Session {
    fn show(&mut self, now: Instant, problems: &mut Vec<String>) {
        let period = self.periods[0];
        if period.round.phase == Phase::Focus {
            let mut held = HELD.locked();
            if held.is_none() {
                let mut wanted = config::get().focus;
                if let Some(resume) = self.resume.take() {
                    wanted = resume.filter(
                        wanted,
                        notifications::dnd_revision(),
                        night_light::revision(),
                    );
                }
                *held = Some(engage(wanted, problems));
                self.owns_focus = true;
                Quiet::write().on = true;
            }
        } else {
            self.rest(problems);
        }
        if modules::on("timer") {
            let activity = Activity::new(
                id(),
                Priority::Ongoing,
                Lifetime::Persistent,
                Scope::Global,
                Interrupt::None,
            )
            .expect("persistent focus countdown")
            .with_detail(Detail::Timer(period.clock, Some(period.round)));
            IslandService::write().post(activity, now);
        }
    }

    fn rest(&mut self, problems: &mut Vec<String>) {
        if !std::mem::take(&mut self.owns_focus) {
            return;
        }
        let mut held = HELD.locked();
        let Some(mut pieces) = held.take() else {
            return;
        };
        if config::get().focus.cast && modules::on("privacy") && Privacy::read().casting() {
            pieces.auto = true;
            *held = Some(pieces);
            return;
        }
        let dnd = turns_off(pieces.dnd, Some(notifications::dnd_revision()));
        let caffeine = turns_off(pieces.caffeine, caffeine::newest());
        let light = turns_off(pieces.night_light, Some(night_light::revision()));
        release(pieces, problems);
        self.resume = Some(Resume {
            dnd: dnd.then(notifications::dnd_revision),
            caffeine,
            night_light: light.then(night_light::revision),
        });
        Quiet::write().on = false;
    }

    fn finish(mut self, claim: bool, problems: &mut Vec<String>) {
        if !claim {
            self.rest(problems);
        }
        if self.profile.is_some() {
            SessionProfile::write().0 = None;
        }
        if modules::on("timer") {
            IslandService::write().withdraw(&id(), Instant::now());
        }
    }
}

fn id() -> Id {
    Id::new(Kind::Timer, "focus-session")
}

// The clock only signals deadlines. Focus changes belong to the draw thread.
struct Wake;
impl Service for Wake {
    fn new() -> Self {
        Self
    }
}

fn wait_until(
    end: Instant,
    mut now: impl FnMut() -> Instant,
    mut recv: impl FnMut(Duration) -> Result<(), mpsc::RecvTimeoutError>,
) -> bool {
    loop {
        let remaining = end.checked_duration_since(now()).unwrap_or_default();
        // Poll even for overdue periods so cancellation stops a backlog of wakes.
        if recv(remaining) != Err(mpsc::RecvTimeoutError::Timeout) {
            return false;
        }
        if remaining.is_zero() {
            return true;
        }
    }
}

pub(super) fn start(plan: Plan) -> Result<Vec<String>, String> {
    static WATCH: Once = Once::new();
    let mut session = SESSION.locked();
    if session.is_some() {
        return Err("focus session already running, use `kanade focus cancel` first".into());
    }
    let target = plan.workspace.map(workspace).transpose()?;
    let now = Instant::now();
    let periods = plan.schedule.periods(config::get().pomodoro, now);
    let ends: Vec<_> = periods.iter().map(|p| p.clock.ends).collect();
    let (cancel, wait) = mpsc::channel::<()>();
    WATCH.call_once(|| service::watch::<Wake>(advance));
    std::thread::Builder::new()
        .name("focus-session".into())
        .spawn(move || {
            for end in ends {
                if !wait_until(end, Instant::now, |duration| wait.recv_timeout(duration)) {
                    break;
                }
                drop(Wake::write());
            }
        })
        .map_err(|e| format!("could not start focus clock: {e}"))?;
    let mut problems = Vec::new();
    let mut running = Session {
        periods,
        owns_focus: false,
        resume: None,
        profile: plan.profile,
        _cancel: cancel,
    };
    running.show(now, &mut problems);
    if let Some(profile) = plan.profile {
        SessionProfile::write().0 = Some(profile);
    }
    *session = Some(running);
    if let Some(target) = target {
        switch_workspace(target, now);
    }
    Ok(problems)
}

fn advance() {
    let mut session = SESSION.locked();
    let Some(running) = session.as_mut() else {
        return;
    };
    let now = Instant::now();
    let mut problems = Vec::new();
    if !expired(&mut running.periods, now) {
        return;
    }
    if running.periods.is_empty() {
        if let Some(finished) = session.take() {
            finished.finish(false, &mut problems);
        }
    } else {
        running.show(now, &mut problems);
    }
    for problem in problems {
        eprintln!("kanade: focus: {problem}");
    }
}

pub(super) fn stop(claim: bool) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(running) = SESSION.locked().take() {
        running.finish(claim, &mut problems);
    }
    problems
}

pub(super) fn status() -> Option<String> {
    let session = SESSION.locked();
    let current = session.as_ref()?.periods[0];
    let round = current.round;
    Some(format!(
        "{} {}/{} · {} left",
        timer::phase(round.phase),
        round.round,
        round.rounds,
        timer::clock(&current.clock, Instant::now())
    ))
}

#[derive(Clone, Copy, PartialEq)]
struct Target {
    stream: u64,
    from: u64,
    index: u32,
    id: u64,
}

fn workspace(index: u32) -> Result<Target, String> {
    let state = Niri::read();
    if !state.connected || crate::lock::holds() {
        return Err("workspace switching unavailable".into());
    }
    let spaces = &state.seen.workspaces;
    let from = spaces
        .iter()
        .find(|w| w.is_focused)
        .ok_or("no focused workspace")?;
    let to = spaces
        .iter()
        .find(|w| w.index == index && w.output == from.output)
        .ok_or_else(|| format!("no workspace {index} on the focused output"))?;
    Ok(Target {
        stream: state.stream_id,
        from: from.id,
        index,
        id: to.id,
    })
}

fn switch_workspace(target: Target, started: Instant) {
    if target.from == target.id {
        return;
    }
    kanade_runtime::worker::run(move || {
        let current = SESSION.locked().as_ref().is_some_and(|s| {
            let first = s.periods[0].clock;
            first.ends - first.length == started && first.ends > Instant::now()
        });
        if !current || workspace(target.index) != Ok(target) {
            return;
        }
        let result = if compositor::ipc::selected() {
            compositor::focus_workspace(target.id)
        } else {
            let action =
                serde_json::json!({"Action":{"FocusWorkspace":{"reference":{"Id":target.id}}}});
            niri::act(&action.to_string())
        };
        if !matches!(result, Ok(niri::Acted::Done)) {
            eprintln!("kanade: focus: workspace switch unconfirmed");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::Request;
    use super::*;

    #[test]
    fn switches_are_opt_in_and_invalid_requests_fail_whole() {
        let Some(Request::Start(plan)) = Request::parse(&["start", "1h30m"]) else {
            panic!()
        };
        assert_eq!(plan.workspace, None);
        assert_eq!(plan.profile, None);
        let periods = plan.schedule.periods(Pomodoro::default(), Instant::now());
        assert_eq!(periods.len(), 1);
        assert_eq!(periods[0].clock.length, Duration::from_secs(5400));
        assert_eq!(Request::parse(&["cancel"]), Some(Request::Cancel));
        assert_eq!(Request::parse(&["status"]), Some(Request::Status));
        for args in [
            &["start", "0s"][..],
            &["start", "25h"],
            &["start"],
            &["cancel", "now"],
            &["pomodoro", "1m", "2m", "3m", "0"],
            &["pomodoro", "--profile", "invalid"],
            &["start", "1m", "--workspace", "0"],
            &["start", "1m", "--profile"],
            &["pomodoro", "--workspace", "1", "--workspace", "2"],
        ] {
            assert_eq!(Request::parse(args), None, "{args:?}");
        }
    }

    #[test]
    fn work_and_breaks_keep_absolute_deadlines_and_end_after_one_cycle() {
        let Some(Request::Start(plan)) = Request::parse(&[
            "pomodoro",
            "2m",
            "20s",
            "1m",
            "2",
            "--profile",
            "glass",
            "--workspace",
            "3",
        ]) else {
            panic!()
        };
        assert_eq!(plan.profile, Some(Profile::Glass));
        assert_eq!(plan.workspace, Some(3));
        let now = Instant::now();
        let periods = plan.schedule.periods(Pomodoro::default(), now);
        let phases: Vec<_> = periods
            .iter()
            .map(|p| (p.round.phase, p.round.round, (p.clock.ends - now).as_secs()))
            .collect();
        assert_eq!(
            phases,
            [
                (Phase::Focus, 1, 120),
                (Phase::Break, 1, 140),
                (Phase::Focus, 2, 260),
                (Phase::LongBreak, 2, 320)
            ]
        );
    }

    #[test]
    fn early_timeout_retries_until_the_final_period_can_expire() {
        let start = Instant::now();
        let length = Duration::from_secs(1);
        let mut periods = Schedule::Single(length).periods(Pomodoro::default(), start);
        let end = periods[0].clock.ends;
        let early = Duration::from_millis(1);
        let mut times = [start, end - early, end].into_iter();
        let mut waits = Vec::new();
        assert!(wait_until(
            end,
            || times.next().unwrap(),
            |duration| {
                waits.push(duration);
                Err(mpsc::RecvTimeoutError::Timeout)
            }
        ));
        assert_eq!(waits, [length, early, Duration::ZERO]);
        assert!(expired(&mut periods, end));
        assert!(periods.is_empty());
    }

    #[test]
    fn cancellation_or_disconnect_stops_the_clock() {
        let now = Instant::now();
        let (cancel, wait) = mpsc::channel();
        cancel.send(()).unwrap();
        assert!(!wait_until(
            now + Duration::from_secs(1),
            || now,
            |d| wait.recv_timeout(d)
        ));
        drop(cancel);
        assert!(!wait_until(now, || now, |d| wait.recv_timeout(d)));
    }

    #[test]
    fn stale_wakes_do_nothing_and_late_wakes_skip_expired_phases() {
        let now = Instant::now();
        let plan = Plan::parse(&["pomodoro", "3s", "1s", "2s", "2"]).unwrap();
        let mut periods = plan.schedule.periods(Pomodoro::default(), now);
        assert!(!expired(&mut periods, now));
        assert!(expired(&mut periods, now + Duration::from_secs(3)));
        assert_eq!(periods[0].round.phase, Phase::Break);
        assert!(expired(&mut periods, now + Duration::from_secs(8)));
        assert_eq!(periods[0].round.phase, Phase::LongBreak);
        assert!(expired(&mut periods, now + Duration::from_secs(9)));
        assert!(periods.is_empty());
    }

    #[test]
    fn defaults_are_taken_from_the_config_at_start() {
        let plan = Plan::parse(&["pomodoro"]).unwrap();
        let periods = plan.schedule.periods(
            Pomodoro {
                work: 3,
                short: 2,
                long: 4,
                rounds: 1,
            },
            Instant::now(),
        );
        assert_eq!(periods.len(), 2);
        assert_eq!(periods[0].clock.length, Duration::from_secs(180));
        assert_eq!(periods[1].clock.length, Duration::from_secs(240));
    }

    #[test]
    fn later_rounds_leave_changes_and_preexisting_switches_alone() {
        let resume = Resume {
            dnd: Some(4),
            caffeine: false,
            night_light: Some(8),
        };
        let wanted = Focus {
            night_light: true,
            ..Focus::default()
        };
        let next = resume.filter(wanted, 6, 8);
        assert!(!next.dnd && !next.caffeine && next.night_light);
        let next = resume.filter(wanted, 4, 9);
        assert!(next.dnd && !next.night_light);
    }
}
