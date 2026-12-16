//! The Media Activity: one Persistent Activity for the active MPRIS player, Media
//! Priority, so it never interrupts.
//!
//! Follows MPRIS signals rather than polling, which would wake Kanade every second to learn
//! nothing: a player announces every change the island shows, only the position
//! goes unannounced. So nothing here runs until a player changes, or a pause runs out.
//!
//! While the Media Surface is open it also feeds its `Playback`: every player, the one it shows,
//! and that one's position, asked once a second. Its controls come back here as
//! `Control`s. Queue reads run separately so a slow TrackList cannot delay transport.

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zbus::{MatchRule, message::Type};

use super::lyrics;
use super::palette;
use crate::bus::{Argument, Bus, SignalEvent, SignalGuard, Value};
use kanade_runtime::service::Service;
use kanade_runtime::{Color, MutexExt};

use super::playback::{
    self, Deck, Keys, Playback, Queue, QueueTrack, QueueView, Remote, Timeline, Tint, TrackTarget,
};
use crate::config;
use crate::island::activity::{
    Activity, Detail, Id, Interrupt, Kind, Lifetime, Priority, Scope, Track,
};
use crate::island::fade::Dissolve;
use crate::island::presentation::Surface;
use crate::island::service::{IslandService, Timings};
use crate::later::Later;
use crate::look::LyricsSource;
use crate::supervise;

// how long a paused player keeps its Activity, so a pause to answer the door does not empty the island
const PAUSED: Duration = Duration::from_secs(30);

const PATH: &str = "/org/mpris/MediaPlayer2";

const TRACK_LIST: &str = "org.mpris.MediaPlayer2.TrackList";
pub(crate) const PAGE_SIZE: usize = 2;
// Tracks is a single array with no server-side pagination. Bound decoding of both replies.
const MAX_QUEUE_BYTES: usize = 1024 * 1024;

const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

// where a player keeps its own name, like "Spotify"
const ROOT: &str = "org.mpris.MediaPlayer2";

// every player owns a bus name starting with this
const PREFIX: &str = "org.mpris.MediaPlayer2.";

// not a player, it mirrors the active one, so it would show that player twice
const PROXY: &str = "org.mpris.MediaPlayer2.playerctld";

const DBUS: &str = "org.freedesktop.DBus";

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

// the shown player's position is asked this often at least while the Surface is open
const POLL: Duration = Duration::from_secs(1);

/*
 * a tick asks just after the shown second should change, so the player has moved past it too, and
 * never sooner than this after the last, so a player that lags behind is not asked in a burst
 */
const PAST: Duration = Duration::from_millis(20);
const GAP: Duration = Duration::from_millis(200);

// set by the Media Surface when it draws, cleared here once it closed
static WATCHED: AtomicBool = AtomicBool::new(false);

/*
 * where the Surface's watch and controls, and the bus watches, reach the follower, once it runs.
 * Made once, so a follower run again after its setup panicked goes on with them: the Surface still
 * reaches it, and no bus watch is doubled
 */
struct Feed {
    send: Sender<Event>,
    events: Mutex<Receiver<Event>>,
    _guards: Vec<SignalGuard>,
}

static FEED: OnceLock<Feed> = OnceLock::new();

impl Feed {
    // the follower's end; one follower runs at a time, and one that panicked left it whole
    fn events(&self) -> MutexGuard<'_, Receiver<Event>> {
        self.events.locked()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Playing,
    Paused,

    // no track loaded, or none it means to go on with
    Stopped,
}

// one open player as MPRIS last told it
#[derive(Debug, Clone, PartialEq)]
struct Player {
    // the unique name like :1.42 its signals come from
    owner: String,

    // like "Spotify", read once, as a player keeps it
    identity: String,
    has_track_list: bool,
    can_control: bool,

    title: String,
    artist: String,
    album: String,

    // `xesam:url`, where a local track's lyrics file lies beside it
    url: String,
    art_url: String,
    status: Status,

    timeline: Timeline,
    can_play: bool,
    can_pause: bool,
    can_previous: bool,
    can_next: bool,

    // what SetPosition names the track by, when it is a path D-Bus takes
    track_id: Option<String>,
    can_seek: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct PeekTarget {
    track: TrackTarget,
    fallback: Option<u64>,
}

impl Player {
    fn target(&self) -> TrackTarget {
        TrackTarget {
            owner: self.owner.clone(),
            track_id: self.track_id.clone(),
        }
    }

    fn peek_target(&self) -> PeekTarget {
        let fallback = self.track_id.is_none().then(|| {
            let mut hash = DefaultHasher::new();
            (
                &self.url,
                &self.title,
                &self.artist,
                &self.album,
                self.timeline.length,
            )
                .hash(&mut hash);
            hash.finish()
        });
        PeekTarget {
            track: self.target(),
            fallback,
        }
    }

    fn peek_buttons(&self) -> [Option<Control>; 3] {
        [
            self.can_previous
                .then(|| Control::Previous(self.owner.clone())),
            if self.status == Status::Playing {
                self.can_pause.then(|| Control::Pause(self.owner.clone()))
            } else {
                self.can_play.then(|| Control::Play(self.owner.clone()))
            },
            self.can_next.then(|| Control::Next(self.owner.clone())),
        ]
    }

    fn accepts_peek(&self, target: &PeekTarget, control: &Control) -> bool {
        self.peek_target() == *target && self.peek_buttons().iter().flatten().any(|c| c == control)
    }

    fn accepts_seek(&self, target: &TrackTarget) -> bool {
        self.can_seek && self.owner == target.owner && self.track_id == target.track_id
    }

    /*
     * from the Player interface's properties, read `at`; anything missing reads as empty, stopped,
     * or unable. MPRIS gives times in microseconds
     */
    fn of(owner: &str, identity: &str, properties: &Value, at: Instant) -> Player {
        let metadata = properties.get("Metadata");
        let micros = |value: &Value| Duration::from_micros(value.number().max(0.0) as u64);
        let able = |property| properties.get(property).bool();

        let status = match properties.get("PlaybackStatus").text() {
            "Playing" => Status::Playing,
            "Paused" => Status::Paused,
            _ => Status::Stopped,
        };

        let length = micros(metadata.get("mpris:length"));
        let track_id = object_path(metadata.get("mpris:trackid").text());

        Player {
            owner: owner.to_owned(),
            identity: identity.to_owned(),
            has_track_list: false,
            can_control: able("CanControl"),
            title: metadata.get("xesam:title").text().to_owned(),

            // MPRIS lists every artist, the island has room for one
            artist: metadata
                .get("xesam:artist")
                .list()
                .first()
                .map_or_else(String::new, |artist| artist.text().to_owned()),

            album: metadata.get("xesam:album").text().to_owned(),
            url: metadata.get("xesam:url").text().to_owned(),
            art_url: metadata.get("mpris:artUrl").text().to_owned(),
            status,

            timeline: Timeline {
                position: micros(properties.get("Position")),
                at,
                length,

                // a player without Rate plays at normal speed
                rate: match (status, properties.get("Rate")) {
                    (Status::Playing, Value::Number(rate)) => *rate,
                    (Status::Playing, _) => 1.0,
                    _ => 0.0,
                },
            },

            // CanControl false means none of the others hold, whatever they say
            can_play: able("CanControl") && able("CanPlay"),
            can_pause: able("CanControl") && able("CanPause"),
            can_previous: able("CanControl") && able("CanGoPrevious"),
            can_next: able("CanControl") && able("CanGoNext"),

            // a stream of unknown length has no place to seek to
            can_seek: able("CanControl")
                && able("CanSeek")
                && !length.is_zero()
                && track_id.is_some(),
            track_id,
        }
    }
}

// every open player by bus name, sorted so the choice among them is stable
#[derive(Debug, Default)]
struct Players {
    open: BTreeMap<String, Player>,

    // the bus name shown last
    active: Option<String>,
}

impl Players {
    // the names a signal's sender owns; usually one
    fn owned_by(&self, owner: &str) -> Vec<String> {
        self.open
            .iter()
            .filter(|(_, player)| player.owner == owner)
            .map(|(name, _)| name.clone())
            .collect()
    }

    /*
     * the one playing, or the one shown last, or the first, so a paused
     * player stays active and the island does not jump to another one
     */
    fn choose(&mut self) -> Option<Seen> {
        let playing = self
            .open
            .iter()
            .find(|(_, player)| player.status == Status::Playing);

        let kept = || {
            let active = self.active.as_deref()?;
            self.open.get_key_value(active)
        };

        let (name, player) = playing
            .or_else(kept)
            .or_else(|| self.open.first_key_value())?;

        let seen = Seen::of(name, player);
        self.active = Some(name.clone());

        Some(seen)
    }
}

// the active player as the island shows it
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    // the player's bus name, stable while it stays open
    key: String,

    status: Status,
    track: Track,
    cover: Option<std::sync::Arc<kanade_lock::Picture>>,
}

impl Seen {
    fn of(name: &str, player: &Player) -> Seen {
        // a player with nothing to say about the track still names itself
        let title = match player.title.as_str() {
            "" => &player.identity,
            title => title,
        };

        let art = file_path(&player.art_url);
        let artwork = palette::artwork(&player.art_url, art.as_deref());

        Seen {
            key: name.to_owned(),
            status: player.status,
            cover: artwork.cover,
            track: Track {
                title: title.to_owned(),
                artist: player.artist.clone(),
                accent: artwork.accent,
                art,
                playing: player.status == Status::Playing,
            },
        }
    }

    fn id(&self) -> Id {
        Id::new(Kind::Media, &self.key)
    }

    fn activity(&self) -> Option<Activity> {
        match Activity::new(
            self.id(),
            Priority::Media,
            Lifetime::Persistent,
            Scope::Global,
            Interrupt::None,
        ) {
            Ok(activity) => Some(activity.with_detail(Detail::Media(self.track.clone()))),
            Err(error) => {
                eprintln!(
                    "kanade: media failed to build activity for {}: {error:?}",
                    self.key
                );
                None
            }
        }
    }
}

// what the bus says, as far as the island cares
enum Event {
    // a player opened, or closed when it has no owner
    Owner { name: String, owner: Option<String> },

    // the session bus came back, with players opened or closed while it was away
    Reconnected,
    Disconnected,
    QueueChanged(String),
    QueueReady(u64, QueueView),

    // some owner's properties changed, which ones is read back in full
    Changed { owner: String },

    // the Media Surface opened, so what it shows is wanted now
    Watch,

    // pressed on the Media Surface
    Control(Control),
    Peek(PeekTarget, Control),

    // `kanade media`, answered once the player has been asked
    Transport(Transport, Later),

    // a place on the timeline asked for, left in `SEEK`
    Seek,
    LockSeek(Instant, Duration),
    LyricSeek(String, Duration),
}

// what `kanade media` asks of the player the island follows
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    PlayPause,
    Next,
    Previous,
}

impl Transport {
    pub fn parse(arguments: &[&str]) -> Option<Transport> {
        match arguments {
            ["play-pause"] => Some(Transport::PlayPause),
            ["next"] => Some(Transport::Next),
            ["previous"] => Some(Transport::Previous),
            _ => None,
        }
    }
}

// what the Media Surface asks of a player, by its bus name
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Play(String),
    Pause(String),
    Previous(String),
    Next(String),

    // show this player until the Surface closes; the Activity keeps following the playing one
    Select(String),

    // turn the player chips to this page until the Surface closes, the shown player unchanged
    Page(usize),

    // move the player this many seconds, back when negative, as the timeline's keys ask
    SeekBy(String, i64),
    Queue(u64, QueueAction),
}

#[derive(Debug, Clone, PartialEq)]
pub enum QueueAction {
    Toggle,
    Page(usize),
    GoTo(String),
}

impl Event {
    // NameOwnerChanged: name, old owner, new owner, empty for none
    fn owner(arguments: &[Value]) -> Option<Event> {
        let [name, _, owner] = arguments else {
            return None;
        };

        let name = name.text();
        let owner = owner.text();

        is_player(name).then(|| Event::Owner {
            name: name.to_owned(),
            owner: (!owner.is_empty()).then(|| owner.to_owned()),
        })
    }

    /*
     * PropertiesChanged: interface, changed, invalidated. TrackList changes only invalidate the queue.
     */
    fn changed(sender: &str, path: &str, arguments: &[Value]) -> Option<Event> {
        let interface = arguments.first().map(Value::text);

        if path == PATH && interface == Some(TRACK_LIST) {
            return Some(Event::QueueChanged(sender.to_owned()));
        }
        (path == PATH && interface == Some(PLAYER)).then(|| Event::Changed {
            owner: sender.to_owned(),
        })
    }

    // Seeked: the one jump in position a player announces, read back like any change
    fn seeked(sender: &str, path: &str) -> Option<Event> {
        (path == PATH).then(|| Event::Changed {
            owner: sender.to_owned(),
        })
    }
}

fn is_player(name: &str) -> bool {
    name.starts_with(PREFIX) && name != PROXY
}

#[derive(Debug, PartialEq)]
enum Change {
    Post(Activity),
    Withdraw(Id),
}

// what was posted, remembered so an event that changes nothing shown posts nothing
#[derive(Debug, Clone, Default)]
struct Follower {
    posted: Option<Seen>,

    // when the posted player paused
    paused: Option<Instant>,
}

impl Follower {
    /*
     * a player shows from its first play; paused, it stays for PAUSED, then goes until it plays
     * again. A player that stops, closes, or that another one playing replaces, goes at once
     */
    fn step(&mut self, seen: Option<Seen>, now: Instant) -> Vec<Change> {
        let mut changes = Vec::new();

        let same = |posted: &Seen| seen.as_ref().is_some_and(|seen| seen.key == posted.key);

        if let Some(posted) = self.posted.take_if(|posted| !same(posted)) {
            changes.push(Change::Withdraw(posted.id()));
            self.paused = None;
        }

        let Some(seen) = seen else {
            return changes;
        };

        match seen.status {
            Status::Playing => self.paused = None,

            // a player first seen paused never played here, so it does not show
            Status::Paused if self.posted.is_none() => return changes,

            Status::Paused => {
                let since = *self.paused.get_or_insert(now);

                if now.duration_since(since) >= PAUSED {
                    return self.withdraw(changes);
                }
            }

            Status::Stopped => return self.withdraw(changes),
        }

        if self.posted.as_ref() != Some(&seen)
            && let Some(activity) = seen.activity()
        {
            changes.push(Change::Post(activity));
            self.posted = Some(seen);
        }

        changes
    }

    /*
     * steps and posts what changed, noting the step only once posted, so a step a panic interrupts
     * is posted again after the restart
     */
    fn advance(&mut self, seen: Option<Seen>, now: Instant, post: impl FnOnce(Vec<Change>)) {
        let mut next = self.clone();

        post(next.step(seen, now));
        *self = next;
    }

    // when a paused Activity runs out, the one moment step() has to run without an event
    fn deadline(&self) -> Option<Instant> {
        self.paused.map(|since| since + PAUSED)
    }

    fn withdraw(&mut self, mut changes: Vec<Change>) -> Vec<Change> {
        if let Some(posted) = self.posted.take() {
            changes.push(Change::Withdraw(posted.id()));
        }

        self.paused = None;
        changes
    }
}

// A page request can outlive a player, a surface visit or a TrackList signal.
// Keep one read in flight and coalesce changes into the newest requested page.
#[derive(Debug, Default)]
struct Browser {
    visit: u64,
    target: Option<(String, u64)>,
    revision: u64,
    view: QueueView,
    start: Option<usize>,
    busy: bool,
}

impl Browser {
    fn bind(&mut self, target: Option<(String, u64)>) {
        if self.target != target {
            self.target = target;
            self.set(QueueView::Closed, None);
        }
    }

    fn set(&mut self, view: QueueView, start: Option<usize>) {
        self.revision += 1;
        self.view = view;
        self.start = start;
    }

    fn invalidate(&mut self, owner: &str) {
        if self.target.as_ref().is_some_and(|(name, _)| name == owner)
            && self.view != QueueView::Closed
        {
            self.set(QueueView::Loading, self.start);
        }
    }

    fn ready(&mut self, revision: u64, view: QueueView) {
        self.busy = false;
        if self.revision == revision {
            if let QueueView::Page { start, .. } = &view {
                self.start = Some(*start);
            }
            self.view = view;
        }
    }

    fn show(
        &mut self,
        player: Option<&Player>,
        generation: Option<u64>,
        visit: u64,
    ) -> Option<Queue> {
        // A close and reopen can both happen between follower ticks.
        if self.visit != visit {
            self.bind(None);
            self.visit = visit;
        }
        let player = player.filter(|p| p.has_track_list && p.can_control);
        self.bind(player.zip(generation).map(|(p, g)| (p.owner.clone(), g)));
        let (owner, _) = self.target.as_ref()?;
        if !self.busy && self.view == QueueView::Loading {
            let owner = owner.clone();
            let current = player?.track_id.clone();
            let revision = self.revision;
            let start = self.start;
            self.busy = std::thread::Builder::new()
                .name("media-queue".into())
                .spawn(move || {
                    let page = queue_page(&owner, current.as_deref(), start);
                    send(Event::QueueReady(
                        revision,
                        page.unwrap_or(QueueView::Unavailable),
                    ));
                })
                .is_ok();
            if !self.busy {
                self.view = QueueView::Unavailable;
            }
        }
        Some(Queue {
            visit,
            revision: self.revision,
            view: self.view.clone(),
        })
    }

    fn action(
        &mut self,
        revision: u64,
        action: &QueueAction,
        generation: Option<u64>,
    ) -> Option<(String, String)> {
        let (owner, bus) = self.target.as_ref()?;
        if self.revision != revision || Some(*bus) != generation {
            return None;
        }
        match (action, &self.view) {
            (QueueAction::Toggle, QueueView::Closed) => self.set(QueueView::Loading, None),
            (QueueAction::Toggle, _) => self.set(QueueView::Closed, None),
            (QueueAction::Page(start), QueueView::Page { total, .. }) if start < total => {
                self.set(QueueView::Loading, Some(*start))
            }
            (QueueAction::GoTo(id), QueueView::Page { tracks, .. })
                if tracks.iter().any(|track| track.id == *id) =>
            {
                return Some((owner.clone(), id.clone()));
            }
            _ => {}
        }
        None
    }
}

fn queue_page(owner: &str, current: Option<&str>, start: Option<usize>) -> Option<QueueView> {
    let bus = zbus::blocking::connection::Builder::session()
        .ok()?
        .method_timeout(Duration::from_secs(2))
        .build()
        .ok()?;
    let reply = bus
        .call_method(
            Some(owner),
            PATH,
            Some(PROPERTIES),
            "Get",
            &(TRACK_LIST, "Tracks"),
        )
        .ok()?;
    if reply.body().len() > MAX_QUEUE_BYTES {
        return None;
    }
    let value: OwnedValue = reply.body().deserialize().ok()?;
    let ids = Vec::<OwnedObjectPath>::try_from(value).ok()?;
    let total = ids.len();
    let start = start.unwrap_or_else(|| {
        ids.iter()
            .position(|id| Some(id.as_str()) == current)
            .unwrap_or(0)
    });
    let start = start.min(total.saturating_sub(1)) / PAGE_SIZE * PAGE_SIZE;
    let ids = &ids[start..(start + PAGE_SIZE).min(total)];
    let mut tracks = Vec::new();
    if !ids.is_empty() {
        let reply = bus
            .call_method(
                Some(owner),
                PATH,
                Some(TRACK_LIST),
                "GetTracksMetadata",
                &(ids,),
            )
            .ok()?;
        if reply.body().len() > MAX_QUEUE_BYTES {
            return None;
        }
        let metadata: Vec<HashMap<String, OwnedValue>> = reply.body().deserialize().ok()?;
        for (offset, id) in ids.iter().enumerate() {
            let fields = metadata.iter().find(|fields| {
                let path = fields.get("mpris:trackid").map(|v| &**v);
                matches!(path, Some(zbus::zvariant::Value::ObjectPath(path)) if path.as_str() == id.as_str())
            })?;
            let title = fields
                .get("xesam:title")
                .and_then(|v| <&str>::try_from(v).ok())
                .unwrap_or("")
                .trim();
            let number = start + offset + 1;
            let label = if title.is_empty() {
                format!("Track {number}")
            } else {
                format!("{number}. {}", title.chars().take(128).collect::<String>())
            };
            tracks.push(QueueTrack {
                id: id.to_string(),
                label,
            });
        }
    }
    Some(QueueView::Page {
        start,
        total,
        tracks,
    })
}

// the Media Surface's side of the follower, idle while the Surface is closed
#[derive(Debug, Default)]
struct Watcher {
    // the player chosen on the Surface, until it closes
    selected: Option<String>,

    // the chip page turned to, until it closes
    page: Option<usize>,

    queue: Browser,

    // what Playback holds, so a tick that changes nothing does not write
    published: Option<Playback>,

    // when to ask the shown player where it is next
    tick: Option<Instant>,

    // the island's, for the Surface's dissolve and tint
    timings: Timings,
}

impl Watcher {
    // the player chosen on the Surface while it is open, else the one the Activity follows
    fn shown<'a>(&self, players: &'a Players) -> Option<(&'a String, &'a Player)> {
        let open = |name: &Option<String>| players.open.get_key_value(name.as_deref()?);

        open(&self.selected)
            .or_else(|| open(&players.active))
            .or_else(|| players.open.first_key_value())
    }

    // A bus name can move directly to another owner without disappearing first.
    fn previous_deck(&self, name: &str, player: &Player) -> Option<&Deck> {
        let deck = self.published.as_ref()?.shown.as_ref()?;
        (deck.name == name && deck.target.owner == player.owner).then_some(deck)
    }

    // writes what the open Surface shows when it changed, and times the next tick
    fn show(&mut self, players: &Players, visit: Option<u64>, now: Instant) {
        let Some(visit) = visit else {
            self.close();
            return;
        };

        self.timings = IslandService::read().timings();
        let shown = self.shown(players);

        // when the shown lyric line changes, if it will
        let mut line_in = None;

        let deck = shown.map(|(name, player)| {
            let seen = Seen::of(name, player);
            let accent = seen.track.accent.map(|(r, g, b)| Color::rgb(r, g, b));

            // a track shown before dissolves to this one, a Surface just opened shows it at once
            let (track, tint) = match self.previous_deck(name, player) {
                Some(last) => {
                    let (mut track, mut tint) = (last.track.clone(), last.accent);

                    let response = self.timings.for_motion(self.timings.track_change());
                    track.to(seen.track, response, now);
                    tint.to(accent, response, now);

                    (track, tint)
                }
                _ => (
                    Dissolve::new(seen.track, self.timings.motion),
                    Tint::new(accent, self.timings.motion),
                ),
            };

            let (lyric, next_line) = lyric(name, player, now);

            line_in = next_line;

            Deck {
                name: name.clone(),
                target: player.target(),
                track,
                timeline: player.timeline,
                lyric,
                accent: tint,
                can_play: player.can_play,
                can_pause: player.can_pause,
                can_previous: player.can_previous,
                can_next: player.can_next,
                can_seek: player.can_seek,
            }
        });

        if deck.is_none() {
            lyrics::stop();
        }

        // a paused player is still asked, it may be moved without playing
        self.tick = deck.as_ref().map(|deck| {
            let second = deck.timeline.next_second(now).map_or(now + POLL, |next| {
                (next + PAST).clamp(now + GAP, now + POLL)
            });

            // a lyric line changes between seconds, so the frame waits for it, never sooner than GAP
            line_in.map_or(second, |line| second.min((line + PAST).max(now + GAP)))
        });

        let playback = Playback {
            players: playback::choices(
                players
                    .open
                    .iter()
                    .map(|(name, player)| (name.clone(), player.identity.clone())),
            ),
            queue: self.queue.show(
                shown.map(|(_, player)| player),
                Bus::session().generation(),
                visit,
            ),
            shown: deck,
            page: self.page,
        };

        if self.published.as_ref() != Some(&playback) {
            *Playback::write() = playback.clone();
            self.published = Some(playback);
        }
    }

    /*
     * the player to ask where it is, once its tick is due; none once the Surface closed, even with
     * a tick still set, since only a Surface on screen polls
     */
    fn poll(&mut self, players: &Players, watching: bool, now: Instant) -> Option<String> {
        if !watching {
            self.close();
            return None;
        }

        if !self.tick.is_some_and(|tick| tick <= now) {
            return None;
        }

        self.shown(players).map(|(name, _)| name.clone())
    }

    // what a press asks of the shown player's bus name; choosing and paging stay on the Surface
    fn take(&mut self, control: Control) -> Option<(&'static str, String)> {
        match control {
            Control::Play(name) => Some(("Play", name)),
            Control::Pause(name) => Some(("Pause", name)),
            Control::Previous(name) => Some(("Previous", name)),
            Control::Next(name) => Some(("Next", name)),
            Control::Select(name) => {
                self.selected = Some(name);
                None
            }
            Control::Page(page) => {
                self.page = Some(page);
                None
            }

            // asked of the bus by the follower, which knows where the player is
            Control::SeekBy(..) | Control::Queue(..) => None,
        }
    }

    // what it shows next time starts over, with nothing to dissolve from
    fn close(&mut self) {
        lyrics::stop();
        self.selected = None;
        self.page = None;
        self.tick = None;
        if self.published.take().is_some_and(|p| p.queue.is_some()) {
            Playback::write().queue = None;
        }
        self.queue.bind(None);
    }
}

/*
 * the lyric line of the shown player's track, and when the next one starts. Lyrics are asked for
 * only here, while the Surface that shows them is open, and looked up only while the track plays
 */
fn lyric(name: &str, player: &Player, now: Instant) -> (Option<String>, Option<Instant>) {
    let mode = config::get().lyrics;

    if mode == LyricsSource::Off {
        lyrics::stop();
        return (None, None);
    }

    let wanted = lyric_request(name, player, mode);
    lyrics::want(&wanted, player.status == Status::Playing);

    let shown = lyrics::line(&wanted, player.timeline.position(now));

    // no new line comes while paused or stopped, and a moving timeline gets there at its rate;
    // a rate near zero would overflow the moment, so no line waits that far
    let next = shown
        .until
        .and_then(|until| playback::until(now, until, player.timeline.rate));

    (shown.text, next)
}

fn lyric_request(name: &str, player: &Player, mode: LyricsSource) -> lyrics::Wanted {
    lyrics::Wanted::new(
        mode,
        &player.url,
        &player.title,
        &player.artist,
        &player.album,
        player.timeline.length,
    )
    .bind(
        name,
        &player.owner,
        player.track_id.as_deref().unwrap_or_default(),
    )
}

pub fn seek_lyric(target: String, to: Duration) {
    send(Event::LyricSeek(target, to));
}

// the lyrics worker found (or gave up on) the shown track: the Surface shows what it found
pub(super) fn lyrics_ready() {
    send(Event::Watch);
}

/*
 * the Media Surface calls this as it draws, so the follower feeds it from then until it closes;
 * only the first call after a close wakes the follower
 */
pub fn watch() {
    if !WATCHED.swap(true, Ordering::Relaxed) {
        send(Event::Watch);
    }
}

// a press on the Media Surface; the bus call happens on the follower, never in the view
pub fn control(control: Control) {
    send(Event::Control(control));
}

// `kanade media play-pause|next|previous`; the follower asks the player and answers `later`
pub fn request(transport: Transport, later: Later) {
    later.unsettled("the player got the call; it may still have acted");

    match FEED.get() {
        Some(feed)
            if feed
                .send
                .send(Event::Transport(transport, later.clone()))
                .is_ok() => {}
        _ => later.refused("no session bus, so no media player to ask"),
    }
}

/*
 * the place a press or drag along the timeline asked for, and whose player. A drag asks on every
 * move, so only the newest waits here and the follower seeks once per look
 */
enum Seek {
    Deck(TrackTarget),
    Peek(PeekTarget),
}

impl Seek {
    fn player<'a>(&self, players: &'a Players, watcher: &Watcher) -> Option<&'a String> {
        let ((name, player), target) = match self {
            Self::Deck(target) => (watcher.shown(players)?, target),
            Self::Peek(target) => (
                players.open.get_key_value(players.active.as_ref()?)?,
                &target.track,
            ),
        };
        player.accepts_seek(target).then_some(name)
    }
}

static SEEK: Mutex<Option<(Seek, Duration)>> = Mutex::new(None);

pub fn seek(target: TrackTarget, to: Duration) {
    *SEEK.locked() = Some((Seek::Deck(target), to));
    send(Event::Seek);
}

pub(crate) fn peek_seek(target: PeekTarget, to: Duration) {
    *SEEK.locked() = Some((Seek::Peek(target), to));
    send(Event::Seek);
}

pub fn lock_seek(at: Instant, to: Duration) {
    send(Event::LockSeek(at, to));
}

fn send(event: Event) {
    if let Some(feed) = FEED.get() {
        drop(feed.send.send(event));
    }
}

// watched, and still open; a closed Surface stops being watched until it draws again
fn watching() -> Option<u64> {
    if !WATCHED.load(Ordering::Relaxed) {
        return None;
    }

    let island = IslandService::read();
    if island.surface() != Some(Surface::Media) {
        WATCHED.store(false, Ordering::Relaxed);
        return None;
    }

    Some(island.visit())
}

/*
 * runs on its own thread for good, blocked until the bus has news or a pause runs out. Without a
 * session bus it ends at once, and Media never shows
 */
pub fn follow() {
    let bus = Bus::session();
    let events = feed(bus).events();

    // kept across a restart, so what Media shows is replaced or withdrawn, never left behind
    let mut follower = Follower::default();
    let mut watcher = Watcher {
        timings: IslandService::read().timings(),
        ..Watcher::default()
    };

    supervise::run("media", || {
        let mut players = Players::default();

        for name in names(bus) {
            if let Some(owner) = owner(bus, &name) {
                players.open.insert(name, read(bus, &owner));
            }
        }

        follow_players(bus, &events, &mut players, &mut follower, &mut watcher);
    });
}

// follows the players until the session bus goes away
fn follow_players(
    bus: Bus,
    events: &Receiver<Event>,
    players: &mut Players,
    follower: &mut Follower,
    watcher: &mut Watcher,
) {
    loop {
        let now = Instant::now();

        let chosen = players.choose();

        publish(players, chosen.as_ref());
        follower.advance(chosen, now, |changes| post(changes, now));
        watcher.show(players, watching(), now);

        let deadline = [follower.deadline(), watcher.tick]
            .into_iter()
            .flatten()
            .min();

        let event = match deadline {
            Some(deadline) => events.recv_timeout(deadline.saturating_duration_since(now)),
            None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };

        match event {
            Ok(Event::Disconnected) => {
                players.open.clear();
                players.active = None;
                watcher.selected = None;
                watcher.queue.bind(None);
            }
            Ok(Event::QueueChanged(owner)) => watcher.queue.invalidate(&owner),
            Ok(Event::QueueReady(revision, view)) => watcher.queue.ready(revision, view),
            Ok(Event::Control(Control::Queue(revision, action))) => {
                if watching() == Some(watcher.queue.visit)
                    && let Some((destination, id)) =
                        watcher.queue.action(revision, &action, bus.generation())
                    && let Some((name, player)) = watcher.shown(players)
                    && player.owner == destination
                    && owner(bus, name).as_ref() == Some(&destination)
                    && watcher.queue.target.as_ref().map(|(_, g)| *g) == bus.generation()
                {
                    let name = name.clone();
                    let result = bus.try_call(
                        &destination,
                        PATH,
                        TRACK_LIST,
                        "GoTo",
                        &[Argument::Path(id)],
                    );
                    watcher.queue.set(
                        if result.is_ok() {
                            QueueView::Closed
                        } else {
                            QueueView::Unavailable
                        },
                        None,
                    );
                    refresh(bus, players, &name);
                }
            }
            Ok(Event::Reconnected) => {
                watcher.queue.bind(None);
                let mut open = BTreeMap::new();
                for name in names(bus) {
                    if let Some(owner) = owner(bus, &name) {
                        open.insert(name, read(bus, &owner));
                    }
                }
                players.open = open;
                if players
                    .active
                    .as_ref()
                    .is_some_and(|active| !players.open.contains_key(active))
                {
                    players.active = None;
                }
                if watcher
                    .selected
                    .as_ref()
                    .is_some_and(|selected| !players.open.contains_key(selected))
                {
                    watcher.selected = None;
                }
            }
            Ok(Event::Owner { name, owner: None }) => {
                players.open.remove(&name);
            }
            Ok(Event::Owner {
                name,
                owner: Some(owner),
            }) => {
                let player = read(bus, &owner);
                players.open.insert(name, player);
            }
            Ok(Event::Changed { owner }) => {
                for name in players.owned_by(&owner) {
                    refresh(bus, players, &name);
                }
            }
            Ok(Event::Watch) => {}
            Ok(Event::Control(control)) => {
                if let Control::SeekBy(name, seconds) = &control {
                    let by = |player: &Player| player.timeline.shifted(*seconds, Instant::now());

                    if let Some(to) = players.open.get(name).map(by) {
                        set_position(bus, players, name, to);
                        refresh(bus, players, name);
                    }

                    continue;
                }

                let Some((method, name)) = watcher.take(control) else {
                    continue;
                };

                // the player announces what changed, read back here too for an answer this frame
                bus.call(&name, PATH, PLAYER, method, &[]);
                refresh(bus, players, &name);
            }
            Ok(Event::Peek(target, control)) => {
                if let Some(name) = players.active.clone()
                    && let Some(player) = players.open.get(&name)
                    && player.accepts_peek(&target, &control)
                    && let Some((method, owner)) = watcher.take(control)
                {
                    bus.call(&owner, PATH, PLAYER, method, &[]);
                    refresh(bus, players, &name);
                }
            }
            Ok(Event::Transport(transport, later)) => {
                later.result(transport_call(bus, players, transport));
            }
            Ok(Event::LockSeek(at, to)) => {
                // Reject a click from an older scene after a track or player change.
                if let Some(name) = players.active.clone()
                    && let Some(player) = players.open.get(&name)
                    && player.can_seek
                    && player.timeline.at == at
                {
                    set_position(bus, players, &name, to);
                    refresh(bus, players, &name);
                }
            }
            Ok(Event::LyricSeek(target, to)) => {
                let mode = config::get().lyrics;
                if mode != LyricsSource::Off
                    && watching().is_some()
                    && let Some((name, player)) = watcher.shown(players)
                    && player.can_seek
                    && to < player.timeline.length
                    && lyric_request(name, player, mode).target == target
                {
                    let name = name.clone();
                    set_position(bus, players, &name, to);
                    refresh(bus, players, &name);
                }
            }
            Ok(Event::Seek) => {
                // only the latest place asked for: a drag asks far faster than a player can seek
                let asked = SEEK.locked().take();

                if let Some((target, to)) = asked
                    && let Some(name) = target.player(players, watcher)
                {
                    let name = name.clone();
                    set_position(bus, players, &name, to);
                    refresh(bus, players, &name);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(name) = watcher.poll(players, watching().is_some(), Instant::now()) {
                    refresh(bus, players, &name);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                eprintln!("kanade: session bus unreachable, no Media Activity");
                publish(players, None);
                follower.advance(None, now, |changes| post(changes, now));
                return;
            }
        }
    }
}

// The expanded deck may follow a different player and stops updating when closed.
#[derive(Clone, PartialEq)]
pub(crate) struct PeekControls {
    pub target: PeekTarget,
    pub buttons: [Option<Control>; 3],
    pub timeline: Timeline,
    pub can_seek: bool,
}

#[derive(Default, PartialEq)]
struct Peek(Option<(Track, PeekControls)>);

impl Service for Peek {
    fn new() -> Self {
        Self::default()
    }

    fn listen() {}
}

pub(crate) fn peek(track: &Track) -> Option<PeekControls> {
    let peek = Peek::read();
    let (shown, controls) = peek.0.as_ref()?;
    (shown == track).then(|| controls.clone())
}

pub(crate) fn press(target: PeekTarget, control: Control) {
    send(Event::Peek(target, control));
}

fn publish(players: &Players, chosen: Option<&Seen>) {
    let peek = chosen.and_then(|seen| {
        let player = players.open.get(&seen.key)?;
        Some((
            seen.track.clone(),
            PeekControls {
                target: player.peek_target(),
                buttons: player.peek_buttons(),
                timeline: player.timeline,
                can_seek: player.can_seek,
            },
        ))
    });
    if Peek::read().0 != peek {
        Peek::write().0 = peek;
    }

    let keys = chosen.and_then(|seen| {
        let player = players.open.get(&seen.key)?;

        Some(Keys {
            playing: player.status == Status::Playing,
            can_play_pause: player.can_play || player.can_pause,
            can_previous: player.can_previous,
            can_next: player.can_next,
        })
    });

    if Remote::read().keys != keys {
        Remote::write().keys = keys;
    }

    let details = chosen.and_then(|seen| {
        let player = players.open.get(&seen.key)?;
        let timeline = player.timeline;
        let line = |text: &str| text.chars().filter(|c| !c.is_control()).take(128).collect();
        Some(kanade_lock::Details {
            title: line(&seen.track.title),
            artist: line(&seen.track.artist),
            cover: seen.cover.clone(),
            progress: player.can_seek.then_some(kanade_lock::Progress {
                at: timeline.at,
                length: timeline.length,
                position: timeline.position,
                rate: timeline.rate,
            }),
        })
    });
    if playback::NowPlaying::read().0 != details {
        playback::NowPlaying::write().0 = details;
    }

    // title and artist, not the player's own name; the Desk reads this only with its switch on
    let caption = chosen
        .and_then(|seen| players.open.get(&seen.key))
        .map(|player| playback::Caption {
            title: player.title.clone(),
            artist: player.artist.clone(),
        })
        .unwrap_or_default();

    if *playback::Caption::read() != caption {
        *playback::Caption::write() = caption;
    }
}

/*
 * asks the player the island follows, the one playing or else the last shown, to play or pause, or
 * to skip; refused when none is open or it says it cannot
 */
fn transport_call(bus: Bus, players: &mut Players, transport: Transport) -> Result<String, String> {
    let Some(Seen { key: name, .. }) = players.choose() else {
        return Err(String::from("no media player is open"));
    };

    let player = &players.open[&name];

    let (method, able) = match transport {
        Transport::PlayPause => ("PlayPause", player.can_play || player.can_pause),
        Transport::Next => ("Next", player.can_next),
        Transport::Previous => ("Previous", player.can_previous),
    };

    if !able {
        return Err(format!("{} cannot do that now", player.identity));
    }

    bus.call(&name, PATH, PLAYER, method, &[]);
    refresh(bus, players, &name);

    Ok(String::new())
}

fn signal_rule(
    path: &'static str,
    interface: &'static str,
    member: &'static str,
) -> Option<MatchRule<'static>> {
    match MatchRule::builder()
        .msg_type(Type::Signal)
        .path(path)
        .and_then(|builder| builder.interface(interface))
        .and_then(|builder| builder.member(member))
    {
        Ok(builder) => Some(builder.build()),
        Err(error) => {
            eprintln!(
                "kanade: media failed to build D-Bus match rule ({path} {interface}.{member}): {error}"
            );
            None
        }
    }
}

// watched before the first look, so a player opening in between is not missed
fn feed(bus: Bus) -> &'static Feed {
    FEED.get_or_init(|| {
        let (send, events) = mpsc::channel();
        let mut guards = Vec::with_capacity(4);

        if let Some(owner_rule) = signal_rule("/org/freedesktop/DBus", DBUS, "NameOwnerChanged") {
            let owner_send = send.clone();
            guards.push(
                bus.watch_signals(owner_rule, true, move |event| match event {
                    SignalEvent::Disconnected => owner_send.send(Event::Disconnected).is_ok(),
                    SignalEvent::Reconnected => owner_send.send(Event::Reconnected).is_ok(),
                    SignalEvent::Signal(signal) => match Event::owner(signal.arguments()) {
                        Some(ev) => owner_send.send(ev).is_ok(),
                        None => true,
                    },
                }),
            );
        }

        if let Some(changed_rule) = signal_rule(PATH, PROPERTIES, "PropertiesChanged") {
            let changed_send = send.clone();
            guards.push(
                bus.watch_signals(changed_rule, false, move |event| match event {
                    SignalEvent::Signal(signal) => {
                        match Event::changed(signal.sender(), signal.path(), signal.arguments()) {
                            Some(ev) => changed_send.send(ev).is_ok(),
                            None => true,
                        }
                    }
                    SignalEvent::Disconnected | SignalEvent::Reconnected => true,
                }),
            );
        }

        if let Ok(rule) = MatchRule::builder()
            .msg_type(Type::Signal)
            .path(PATH)
            .and_then(|rule| rule.interface(TRACK_LIST))
        {
            let queue_send = send.clone();
            guards.push(bus.watch_signals(rule.build(), false, move |event| {
                match event {
                    SignalEvent::Signal(signal) => queue_send
                        .send(Event::QueueChanged(signal.sender().to_owned()))
                        .is_ok(),
                    _ => true,
                }
            }));
        }

        if let Some(seeked_rule) = signal_rule(PATH, PLAYER, "Seeked") {
            let seeked_send = send.clone();
            guards.push(
                bus.watch_signals(seeked_rule, false, move |event| match event {
                    SignalEvent::Signal(signal) => {
                        match Event::seeked(signal.sender(), signal.path()) {
                            Some(ev) => seeked_send.send(ev).is_ok(),
                            None => true,
                        }
                    }
                    SignalEvent::Disconnected | SignalEvent::Reconnected => true,
                }),
            );
        }

        Feed {
            send,
            events: Mutex::new(events),
            _guards: guards,
        }
    })
}

fn post(changes: Vec<Change>, now: Instant) {
    if changes.is_empty() {
        return;
    }

    let mut island = IslandService::write();

    for change in changes {
        match change {
            Change::Post(activity) => island.post(activity, now),
            Change::Withdraw(id) => island.withdraw(&id, now),
        }
    }
}

// every player open now
fn names(bus: Bus) -> Vec<String> {
    let names = bus.call(DBUS, "/org/freedesktop/DBus", DBUS, "ListNames", &[]);

    names
        .list()
        .iter()
        .map(Value::text)
        .filter(|name| is_player(name))
        .map(String::from)
        .collect()
}

// none when the player closed before it was asked
fn owner(bus: Bus, name: &str) -> Option<String> {
    let owner = bus.call(
        DBUS,
        "/org/freedesktop/DBus",
        DBUS,
        "GetNameOwner",
        &[Argument::from(name)],
    );

    Some(owner.text().to_owned()).filter(|owner| !owner.is_empty())
}

fn read(bus: Bus, owner: &str) -> Player {
    let identity = get_all(bus, owner, ROOT);

    let mut player = Player::of(
        owner,
        identity.get("Identity").text(),
        &get_all(bus, owner, PLAYER),
        Instant::now(),
    );
    player.has_track_list = identity.get("HasTrackList").bool();
    player
}

// an open player read again, keeping who it is
fn refresh(bus: Bus, players: &mut Players, name: &str) {
    refresh_with(players, name, |owner| get_all(bus, owner, PLAYER));
}

fn refresh_with(players: &mut Players, name: &str, fetch: impl FnOnce(&str) -> Value) {
    let Some(player) = players.open.get_mut(name) else {
        return;
    };

    // The well-known name may already belong to a replacement while its signal is queued.
    let properties = fetch(&player.owner);
    let has_track_list = player.has_track_list;
    *player = Player::of(&player.owner, &player.identity, &properties, Instant::now());
    player.has_track_list = has_track_list;
}

/*
 * moves a player that can seek to `to`, kept within its track: past the end a player does nothing,
 * or skips on. The track is named by the player's own id, so a seek meant for a track since
 * replaced is ignored by it
 */
fn set_position(bus: Bus, players: &Players, name: &str, to: Duration) {
    let Some(player) = players.open.get(name).filter(|player| player.can_seek) else {
        return;
    };
    let Some(track) = player.track_id.clone() else {
        return;
    };

    let to = to.min(player.timeline.length);
    let micros = i64::try_from(to.as_micros()).unwrap_or(i64::MAX);

    bus.call(
        &player.owner,
        PATH,
        PLAYER,
        "SetPosition",
        &[Argument::Path(track), Argument::Long(micros)],
    );
}

/*
 * a player's track id when it is an object path D-Bus takes: `/`, or `/` and elements of letters,
 * digits and `_` between slashes. A player may say any text, and an argument that is not one would
 * panic the bus layer
 */
fn object_path(text: &str) -> Option<String> {
    let valid = text == "/"
        || text.strip_prefix('/').is_some_and(|rest| {
            rest.split('/').all(|element| {
                !element.is_empty()
                    && element
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            })
        });

    valid.then(|| text.to_owned())
}

// every property of an interface in one call, as a map
fn get_all(bus: Bus, name: &str, interface: &str) -> Value {
    bus.call(
        name,
        PATH,
        PROPERTIES,
        "GetAll",
        &[Argument::from(interface)],
    )
}

// only a local file can be drawn or read; a web link, like Spotify's, falls back to none
pub(super) fn file_path(url: &str) -> Option<String> {
    let path = url.strip_prefix("file://")?;

    // a file:// link may carry a host, which can only be this machine
    let path = path.strip_prefix("localhost").unwrap_or(path);

    path.starts_with('/').then(|| unescape(path))?
}

// a link escapes bytes as %XX; one that does not decode to UTF-8 is not a path the runtime can open
pub(super) fn unescape(path: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();

    while let Some((&byte, after)) = rest.split_first() {
        let hex = after
            .get(..2)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());

        match (byte, hex) {
            (b'%', Some(decoded)) => {
                bytes.push(decoded);
                rest = &after[2..];
            }
            _ => {
                bytes.push(byte);
                rest = after;
            }
        }
    }

    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(properties: &[(&str, Value)], metadata: &[(&str, Value)]) -> Player {
        let map = |pairs: &[(&str, Value)]| -> BTreeMap<String, Value> {
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect()
        };

        let mut properties = map(properties);
        properties.insert(String::from("Metadata"), Value::Map(map(metadata)));

        Player::of(":1.2", "mpv", &Value::Map(properties), Instant::now())
    }

    #[test]
    fn queue_reopen_hides_the_snapshot_and_invalidates_pending_actions() {
        let mut browser = Browser::default();
        let mut p = player(&[("CanControl", Value::Bool(true))], &[]);
        p.has_track_list = true;
        let closed = browser.show(Some(&p), Some(1), 7).unwrap();
        browser.action(closed.revision, &QueueAction::Toggle, Some(1));
        let revision = browser.revision;
        browser.ready(
            revision,
            QueueView::Page {
                start: 0,
                total: 1,
                tracks: vec![QueueTrack {
                    id: "/song".into(),
                    label: "Private title".into(),
                }],
            },
        );
        let published = Playback {
            queue: browser.show(Some(&p), Some(1), 7),
            ..Playback::default()
        };
        assert!(published.for_visit(Some(7)).queue.is_some());
        assert!(published.for_visit(None).queue.is_none());
        assert!(published.for_visit(Some(8)).queue.is_none());
        let reopened = browser.show(Some(&p), Some(1), 8).unwrap();
        assert_eq!(reopened.view, QueueView::Closed);
        assert_ne!(reopened.revision, revision);
        browser.ready(revision, QueueView::Unavailable);
        browser.action(revision, &QueueAction::Toggle, Some(1));
        assert_eq!(browser.view, QueueView::Closed);
    }

    #[test]
    fn queue_actions_require_a_live_owner_generation_and_visible_track() {
        let mut browser = Browser::default();
        let mut p = player(&[("CanControl", Value::Bool(true))], &[]);
        assert_eq!(browser.show(Some(&p), Some(1), 7), None);
        p.has_track_list = true;
        let closed = browser.show(Some(&p), Some(1), 7).unwrap();
        assert_eq!(
            browser.action(closed.revision, &QueueAction::Toggle, Some(1)),
            None
        );
        assert_eq!(browser.view, QueueView::Loading);
        let revision = browser.revision;
        browser.ready(
            revision,
            QueueView::Page {
                start: 0,
                total: 1,
                tracks: vec![QueueTrack {
                    id: "/song".into(),
                    label: "Song".into(),
                }],
            },
        );
        let jump = QueueAction::GoTo("/song".into());
        assert_eq!(
            browser.action(revision, &jump, Some(1)),
            Some((p.owner.clone(), "/song".into()))
        );
        assert_eq!(browser.action(revision, &jump, Some(2)), None);
        assert_eq!(
            browser.action(revision, &QueueAction::GoTo("/other".into()), Some(1)),
            None
        );
        browser.invalidate(&p.owner);
        assert_eq!(browser.action(revision, &jump, Some(1)), None);
        let stale = browser.revision;
        p.owner = ":1.3".into();
        assert_eq!(
            browser.show(Some(&p), Some(1), 7).unwrap().view,
            QueueView::Closed
        );
        browser.ready(stale, QueueView::Unavailable);
        assert_eq!(browser.view, QueueView::Closed);
        assert_eq!(browser.show(Some(&p), None, 7), None);
    }

    #[test]
    fn peek_only_accepts_current_owner_track_and_supported_action() {
        let mut player = player(&[], &[]);
        player.can_next = true;
        player.can_play = true;
        let target = player.peek_target();
        let play = Control::Play(player.owner.clone());
        assert_eq!(
            player.peek_buttons(),
            [
                None,
                Some(play.clone()),
                Some(Control::Next(player.owner.clone()))
            ]
        );
        assert!(player.accepts_peek(&target, &play));
        player.status = Status::Playing;
        assert!(!player.accepts_peek(&target, &play));
        assert_eq!(player.peek_buttons()[1], None);
        player.can_pause = true;
        let pause = Control::Pause(player.owner.clone());
        assert!(player.accepts_peek(&target, &pause));
        player.track_id = Some("/replacement".into());
        assert!(!player.accepts_peek(&target, &pause));
        player.track_id = None;
        player.owner = ":1.3".into();
        assert!(!player.accepts_peek(&target, &pause));
    }

    #[test]
    fn peek_rejects_a_press_after_track_replacement_without_mpris_ids() {
        let mut player = player(&[], &[]);
        player.can_next = true;
        player.title = "First".into();
        let next = Control::Next(player.owner.clone());
        let pressed = player.peek_target();
        assert_eq!(player.track_id, None);
        player.timeline.position = Duration::from_secs(1);
        assert!(player.accepts_peek(&pressed, &next));

        player.title = "Second".into();
        assert_ne!(pressed, player.peek_target());
        assert!(!player.accepts_peek(&pressed, &next));
        assert!(player.accepts_peek(&player.peek_target(), &next));
    }

    #[test]
    fn refresh_keeps_track_and_art_with_the_observed_owner_until_replacement_is_processed() {
        let name = "org.mpris.MediaPlayer2.mpv";
        let mut players = Players::default();
        players.open.insert(name.into(), player(&[], &[]));

        refresh_with(&mut players, name, |destination| {
            let track = match destination {
                ":1.2" => "/original",
                ":1.3" => "/replacement",
                other if other == name => "/replacement",
                _ => panic!("unexpected destination {destination}"),
            };
            let metadata = BTreeMap::from([
                ("mpris:trackid".into(), Value::Text(track.into())),
                (
                    "mpris:artUrl".into(),
                    Value::Text(format!("file://{track}.png")),
                ),
            ]);
            Value::Map(BTreeMap::from([("Metadata".into(), Value::Map(metadata))]))
        });

        let refreshed = &players.open[name];
        assert_eq!(refreshed.owner, ":1.2");
        assert_eq!(refreshed.track_id.as_deref(), Some("/original"));
        assert_eq!(refreshed.art_url, "file:///original.png");
    }

    #[test]
    fn artwork_transitions_never_follow_a_replacement_owner() {
        let mut p = player(&[], &[]);
        let mut watcher = Watcher::default();
        let motion = watcher.timings.motion;
        watcher.published = Some(Playback {
            shown: Some(Deck {
                name: "mpv".into(),
                target: p.target(),
                track: Dissolve::new(Track::default(), motion),
                timeline: p.timeline,
                lyric: None,
                accent: Tint::new(None, motion),
                can_play: false,
                can_pause: false,
                can_previous: false,
                can_next: false,
                can_seek: false,
            }),
            ..Playback::default()
        });

        assert!(watcher.previous_deck("mpv", &p).is_some());
        assert!(watcher.previous_deck("other", &p).is_none());
        p.owner = ":1.3".into();
        assert!(watcher.previous_deck("mpv", &p).is_none());
    }

    #[test]
    fn peek_seek_follows_only_the_active_track_even_with_a_different_deck_selection() {
        let mut active = player(&[], &[]);
        active.can_seek = true;
        active.track_id = Some("/track/1".into());
        active.timeline.length = Duration::from_secs(60);
        let seek = Seek::Peek(active.peek_target());
        let mut players = Players::default();
        players.open.insert("active".into(), active);
        players.open.insert("deck".into(), player(&[], &[]));
        players.active = Some("active".into());
        let watcher = Watcher {
            selected: Some("deck".into()),
            ..Watcher::default()
        };
        assert_eq!(seek.player(&players, &watcher), players.active.as_ref());
        players.open.get_mut("active").unwrap().can_seek = false;
        assert!(seek.player(&players, &watcher).is_none());
        let active = players.open.get_mut("active").unwrap();
        active.can_seek = true;
        active.track_id = Some("/track/2".into());
        assert!(seek.player(&players, &watcher).is_none());
    }

    #[test]
    fn queued_drag_cannot_seek_identical_metadata_on_another_track_or_owner() {
        let mut p = player(
            &[
                ("CanControl", Value::Bool(true)),
                ("CanSeek", Value::Bool(true)),
            ],
            &[
                ("xesam:title", Value::Text("Repeat".into())),
                ("mpris:length", Value::Number(60e6)),
                ("mpris:trackid", Value::Text("/track/1".into())),
            ],
        );
        let original = p.target();
        assert!(p.accepts_seek(&original));
        p.track_id = Some("/track/2".into());
        assert_ne!(p.target(), original);
        assert!(!p.accepts_seek(&original));
        let replacement = p.target();
        p.owner = ":1.3".into();
        assert!(!p.accepts_seek(&replacement));
    }

    #[test]
    fn lyric_targets_survive_polls_but_never_follow_another_player_or_track() {
        let mut p = player(&[], &[]);
        let target = |name: &str, p: &Player| lyric_request(name, p, LyricsSource::Local).target;
        let first = target("mpv", &p);
        p.timeline.position = Duration::from_secs(5);
        assert_eq!(target("mpv", &p), first);
        assert_ne!(target("other", &p), first);
        p.owner = ":1.3".into();
        assert_ne!(target("mpv", &p), first);
        let second = target("mpv", &p);
        p.track_id = Some("/new".into());
        assert_ne!(target("mpv", &p), second);
        let third = target("mpv", &p);
        p.url = "file:///other.flac".into();
        assert_ne!(target("mpv", &p), third);
    }

    // a player may say any text for a track id, and the bus layer panics on a bad path
    #[test]
    fn a_track_id_that_is_no_object_path_is_never_sent() {
        assert!(object_path("/org/mpris/MediaPlayer2/Track/7").is_some());
        assert!(object_path("/").is_some());

        for bad in ["", "no-slash", "/a/", "//", "/a b", "/a-b", "/é"] {
            assert_eq!(object_path(bad), None, "{bad:?}");
        }
    }

    // CanSeek alone is not enough: SetPosition names the track and wants a length to seek within
    #[test]
    fn seeking_needs_the_player_to_say_so_a_track_and_a_length() {
        let control = [
            ("CanControl", Value::Bool(true)),
            ("CanSeek", Value::Bool(true)),
        ];
        let track = |length: f64, id: &str| {
            [
                ("mpris:length", Value::Number(length)),
                ("mpris:trackid", Value::Text(id.to_owned())),
            ]
        };

        assert!(player(&control, &track(60e6, "/t/1")).can_seek);
        assert!(!player(&control, &track(0.0, "/t/1")).can_seek);
        assert!(!player(&control, &track(60e6, "")).can_seek);
        assert!(!player(&[("CanSeek", Value::Bool(true))], &track(60e6, "/t/1")).can_seek);
    }
}
