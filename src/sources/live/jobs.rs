use std::time::Instant;

use super::{
    Action, Board, FULL, Job, Request, TITLE, action, check, client_id, line, without_format,
};

pub(super) fn parse(args: &[&str]) -> Option<Request> {
    let [kind, id, done, total, title, specs @ ..] = args else {
        return None;
    };
    let (name, unit) = match *kind {
        "download" => ("Download", "bytes"),
        "transfer" => ("Transfer", "bytes"),
        "build" => ("Build", "steps"),
        _ => return None,
    };
    let done = done.parse::<u64>().ok()?;
    let total = total.parse::<u64>().ok()?;
    let title = line(&[&without_format(title)], TITLE);
    if !client_id(id)
        || total == 0
        || done > total
        || title.is_empty()
        || specs.len() > super::ACTIONS
    {
        return None;
    }
    Some(Request::Job {
        id: (*id).into(),
        title,
        detail: format!("{name} · {done} of {total} {unit}"),
        progress: (u128::from(done) * u128::from(FULL) / u128::from(total)) as u16,
        actions: specs
            .iter()
            .map(|spec| action(spec))
            .collect::<Option<_>>()?,
    })
}

impl Board {
    pub(super) fn track(
        &mut self,
        id: &str,
        title: String,
        detail: String,
        progress: u16,
        actions: Vec<Action>,
        now: Instant,
    ) -> Result<Option<Job>, String> {
        check(&actions)?;
        let fresh = !self.live.contains_key(id);
        if fresh {
            self.start(id, title.clone(), now)?;
        }
        let post = self.alter(id, now, |entry| {
            entry.job.title = title;
            entry.job.detail = detail;
            entry.job.progress = Some(progress);
            entry.actions = actions;
            entry.pending = None;
        })?;
        if fresh && let Some(entry) = self.live.get_mut(id) {
            // The initial post already includes the first sample.
            entry.held = false;
        }
        Ok((fresh || post).then(|| self.live[id].job.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::live::REPOST;

    #[test]
    fn counts_are_bounded_and_do_not_overflow() {
        for kind in ["download", "build", "transfer"] {
            let max = u64::MAX.to_string();
            let Some(Request::Job {
                progress, detail, ..
            }) = Request::parse(&["job", kind, "a", &max, &max, "Job"])
            else {
                panic!()
            };
            assert_eq!(progress, FULL);
            assert!(detail.ends_with(if kind == "build" { "steps" } else { "bytes" }));
        }
        for (kind, id, done, total) in [
            ("other", "x", "1", "2"),
            ("build", "launcher.x", "1", "2"),
            ("build", "x", "0", "0"),
            ("transfer", "x", "4", "3"),
        ] {
            assert!(Request::parse(&["job", kind, id, done, total, "Job"]).is_none());
        }
    }

    #[test]
    fn updates_preserve_presses_and_coalesce_without_restarting() {
        let now = Instant::now();
        let mut board = Board::new();
        let update = |board: &mut Board, done, spec| {
            let Request::Job {
                id,
                title,
                detail,
                progress,
                actions,
            } = Request::parse(&["job", "build", "a", done, "4", "Compile", spec]).unwrap()
            else {
                panic!()
            };
            board.track(&id, title, detail, progress, actions, now)
        };
        assert!(update(&mut board, "1", "cancel=Cancel").is_err());
        assert!(board.live.is_empty());
        let first = update(&mut board, "1", "cancel=Abort").unwrap().unwrap();
        assert_eq!(first.progress, Some(250));
        assert_eq!(board.held_until(), None);
        assert!(board.press("a", first.serial, "cancel", now));
        assert!(update(&mut board, "3", "cancel=Abort").unwrap().is_none());
        assert_eq!(board.pressed("a", now).unwrap(), "cancel");
        let posted = board.flush(now + REPOST);
        assert_eq!(posted[0].1.serial, first.serial);
        assert_eq!(posted[0].1.progress, Some(750));
    }
}
