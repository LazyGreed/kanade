//! Subscribe before reading the first snapshot. Event and command sockets must belong
//! to the same process, including during compositor replacement.
mod hyprland;
mod sway;

use crate::backoff::Backoff;
use crate::island::activity::Workspace;
use crate::sources::{
    json::Json,
    niri::{
        self, Acted, Focused, FocusedWindow, Niri, Seen, StripWindow, UrgentWorkspace,
        WorkspaceInfo,
    },
};
use kanade_runtime::{MutexExt, service::Service};
use rustix::net::{UCred, sockopt::socket_peercred};
use std::collections::BTreeMap;
use std::io::{self, BufReader};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

const MAX: usize = 16 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) enum Backend {
    Sway(PathBuf),
    Hyprland(PathBuf),
}
static BACKEND: OnceLock<Option<Backend>> = OnceLock::new();
pub(crate) fn selected() -> bool {
    matches!(BACKEND.get(), Some(Some(_)))
}

pub(crate) fn backend() -> Option<&'static Backend> {
    BACKEND
        .get_or_init(|| {
            if super::active() != super::Compositor::None {
                return None;
            }
            let sway = std::env::var_os("SWAYSOCK")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(Backend::Sway);
            let hypr = hyprland::directory().map(Backend::Hyprland);
            [sway, hypr]
                .into_iter()
                .flatten()
                .find(|backend| UnixStream::connect(backend.event_path()).is_ok())
        })
        .as_ref()
}

impl Backend {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Sway(_) => "sway",
            Self::Hyprland(_) => "hyprland",
        }
    }
    fn event_path(&self) -> PathBuf {
        match self {
            Self::Sway(path) => path.clone(),
            Self::Hyprland(dir) => dir.join(".socket2.sock"),
        }
    }
    fn socket(&self, peer: UCred) -> io::Result<UnixStream> {
        let path = match self {
            Self::Sway(path) => path.clone(),
            Self::Hyprland(dir) => dir.join(".socket.sock"),
        };
        let stream = UnixStream::connect(path)?;
        if socket_peercred(&stream)? != peer {
            return Err(stale());
        }
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        Ok(stream)
    }
    fn uses_lua(&self, peer: UCred) -> io::Result<bool> {
        match self {
            Self::Hyprland(_) => hyprland::uses_lua(self.socket(peer)?),
            Self::Sway(_) => Ok(false),
        }
    }
    fn snapshot(&self, peer: UCred) -> io::Result<Seen> {
        match self {
            Self::Sway(_) => sway::snapshot(self.socket(peer)?),
            Self::Hyprland(_) => hyprland::snapshot(|| self.socket(peer)),
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid compositor response")
}
fn stale() -> io::Error {
    io::Error::other("workspace or window no longer confirmed")
}
fn unsupported() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "unsupported compositor action")
}
fn title(v: &Json) -> String {
    v.as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// Native IDs (especially Hyprland addresses) can be reused. Only consecutive
// snapshots on one event connection retain the same public handles.
#[derive(Default, Clone)]
struct Handles {
    windows: BTreeMap<u64, u64>,
    workspaces: BTreeMap<u64, u64>,
}
static NEXT: AtomicU64 = AtomicU64::new(1);
fn fresh() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}
impl Handles {
    fn bind(&mut self, seen: &mut Seen) {
        self.workspaces = seen
            .workspaces
            .iter_mut()
            .map(|ws| {
                let raw = ws.id;
                ws.id = self.workspaces.get(&raw).copied().unwrap_or_else(fresh);
                (raw, ws.id)
            })
            .collect();
        self.windows = seen
            .windows
            .iter_mut()
            .map(|w| {
                let raw = w.id;
                w.id = self.windows.get(&raw).copied().unwrap_or_else(fresh);
                w.workspace_id = w
                    .workspace_id
                    .and_then(|id| self.workspaces.get(&id).copied());
                (raw, w.id)
            })
            .collect();
    }
}

fn complete(seen: &mut Seen) {
    seen.workspaces
        .sort_by_key(|ws| (ws.output.clone(), ws.index));
    let mut counts = BTreeMap::new();
    for ws in &seen.workspaces {
        *counts.entry(ws.output.clone()).or_insert(0u32) += 1;
    }
    let mut positions = BTreeMap::new();
    for ws in &mut seen.workspaces {
        let pos = positions.entry(ws.output.clone()).or_insert(0u32);
        *pos += 1;
        ws.index = *pos;
        let count = counts[&ws.output];
        if ws.is_focused {
            seen.focused_output = ws.output.clone();
            seen.workspace = Some(Focused {
                id: ws.id,
                output: ws.output.clone(),
                workspace: Workspace {
                    index: ws.index,
                    count,
                    name: ws.name.clone(),
                },
            });
        }
        if let Some(output) = &ws.output
            && seen
                .windows
                .iter()
                .any(|w| w.workspace_id == Some(ws.id) && w.is_urgent)
        {
            seen.urgent.push(UrgentWorkspace {
                id: ws.id,
                output: output.clone(),
                index: ws.index,
                count,
                name: ws.name.clone(),
            });
        }
    }
    seen.focused_window = seen
        .windows
        .iter()
        .find(|w| w.is_focused)
        .map(|w| FocusedWindow {
            id: w.id,
            title: w.title.clone(),
            app_id: w.app_id.clone(),
            is_floating: w.is_floating,
            tile_count: 1,
            column_width: None,
            workspace_id: w.workspace_id,
        });
}

struct Session {
    stream: u64,
    revision: u64,
    peer: UCred,
    handles: Handles,
    seen: Seen,
}
static SESSION: Mutex<Option<Session>> = Mutex::new(None);

impl Session {
    fn confirms(
        &self,
        stream: u64,
        raw: u64,
        id: u64,
        source: u64,
        destination: Option<(u64, u64)>,
    ) -> bool {
        self.stream == stream
            && self.handles.windows.get(&raw) == Some(&id)
            && self
                .handles
                .workspaces
                .values()
                .any(|handle| *handle == source)
            && destination
                .is_none_or(|(raw, target)| self.handles.workspaces.get(&raw) == Some(&target))
            && self
                .seen
                .windows
                .iter()
                .any(|w| w.id == id && w.workspace_id == Some(source))
    }
}

pub(crate) fn follow(backend: &Backend) {
    let mut backoff = Backoff::new(Duration::from_millis(250), Duration::from_secs(15));
    loop {
        let started = Instant::now();
        let _ = listen(backend);
        SESSION.locked().take();
        if Niri::read().connected {
            *Niri::write() = Niri::default();
            niri::publish_workspace_windows(None);
        }
        std::thread::sleep(backoff.after(started.elapsed(), Duration::from_secs(30)));
    }
}
fn listen(backend: &Backend) -> io::Result<()> {
    let mut events = UnixStream::connect(backend.event_path())?;
    let peer = socket_peercred(&events)?;
    if matches!(backend, Backend::Sway(_)) {
        sway::subscribe(&mut events)?;
    }
    let stream = fresh();
    *SESSION.locked() = Some(Session {
        stream,
        revision: fresh(),
        peer,
        handles: Handles::default(),
        seen: Seen::default(),
    });
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::scope(|scope| {
        scope.spawn(|| drain(backend, &events, &SESSION, tx));
        let mut initial = true;
        let result = loop {
            match refresh(&SESSION, || backend.snapshot(peer), initial) {
                Err(e) => break Err(e),
                Ok(Some(seen)) => {
                    initial = false;
                    *Niri::write() = Niri {
                        stream_id: stream,
                        connected: true,
                        seen: seen.clone(),
                    };
                    niri::publish_workspace_windows(Some(&seen.windows));
                }
                Ok(None) => {}
            }
            if rx.recv().is_err() {
                break Err(stale());
            }
        };
        // Wake a blocked reader on snapshot failure before joining it.
        let _ = events.shutdown(std::net::Shutdown::Both);
        result
    })
}

fn drain(
    backend: &Backend,
    events: &UnixStream,
    session: &Mutex<Option<Session>>,
    tx: std::sync::mpsc::SyncSender<()>,
) {
    let mut reader = BufReader::new(events);
    loop {
        let event = match backend {
            Backend::Sway(_) => sway::event(&mut reader),
            Backend::Hyprland(_) => hyprland::event(&mut reader, session),
        };
        if event.is_err() {
            session.locked().take();
            return;
        }
        // Coalesce refreshes, never block lifecycle events behind snapshot I/O.
        let _ = tx.try_send(());
    }
}

fn refresh(
    session: &Mutex<Option<Session>>,
    snapshot: impl FnOnce() -> io::Result<Seen>,
    initial: bool,
) -> io::Result<Option<Seen>> {
    let (revision, mut handles) = {
        let state = session.locked();
        let s = state.as_ref().ok_or_else(stale)?;
        (s.revision, s.handles.clone())
    };
    let mut seen = snapshot()?;
    handles.bind(&mut seen);
    complete(&mut seen);
    let mut state = session.locked();
    let s = state.as_mut().ok_or_else(stale)?;
    if s.revision != revision || (!initial && s.seen == seen) {
        return Ok(None);
    }
    s.handles = handles;
    s.seen = seen.clone();
    Ok(Some(seen))
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Focus,
    Close,
    Move(u64),
    FocusWorkspace,
}
pub(crate) fn focus_workspace(id: u64) -> io::Result<Acted> {
    let backend = backend().ok_or_else(unsupported)?;
    let (peer, revision, raw) = {
        let state = SESSION.locked();
        let session = state.as_ref().ok_or_else(stale)?;
        let raw = session
            .handles
            .workspaces
            .iter()
            .find_map(|(raw, handle)| (*handle == id).then_some(*raw))
            .ok_or_else(stale)?;
        (session.peer, session.revision, raw)
    };
    let lua = backend.uses_lua(peer)?;
    let now = backend.snapshot(peer)?;
    let workspace = now
        .workspaces
        .iter()
        .find(|ws| ws.id == raw)
        .ok_or_else(stale)?;
    let socket = backend.socket(peer)?;
    if crate::lock::holds()
        || !SESSION
            .locked()
            .as_ref()
            .is_some_and(|s| s.revision == revision && s.handles.workspaces.get(&raw) == Some(&id))
    {
        return Err(stale());
    }
    match backend {
        Backend::Sway(_) => sway::send(socket, raw, Action::FocusWorkspace, Some(workspace)),
        Backend::Hyprland(_) => {
            hyprland::send(socket, raw, Action::FocusWorkspace, Some(workspace), lua)
        }
    }
}
pub(crate) fn act(request: &Json) -> io::Result<Acted> {
    let action = &request["Action"];
    if action.as_object().is_none_or(|obj| obj.len() != 1) {
        return Err(unsupported());
    }
    let (id, op) = if let Some(id) = action["FocusWindow"]["id"].as_u64() {
        (id, Action::Focus)
    } else if let Some(id) = action["CloseWindow"]["id"].as_u64() {
        (id, Action::Close)
    } else {
        return Err(unsupported());
    };
    dispatch(id, op, None, || true)
}

pub(crate) fn dispatch(
    id: u64,
    action: Action,
    drag: Option<(u64, u64)>,
    current: impl Fn() -> bool,
) -> io::Result<Acted> {
    let backend = backend().ok_or_else(unsupported)?;
    let (peer, stream, revision, mut handles, source) = {
        let state = SESSION.locked();
        let session = state.as_ref().ok_or_else(stale)?;
        let source = session
            .seen
            .windows
            .iter()
            .find(|w| w.id == id)
            .and_then(|w| w.workspace_id)
            .ok_or_else(stale)?;
        if drag.is_some_and(|expected| expected != (session.stream, source)) {
            return Err(stale());
        }
        (
            session.peer,
            session.stream,
            session.revision,
            session.handles.clone(),
            source,
        )
    };
    let lua = backend.uses_lua(peer)?;
    let mut now = backend.snapshot(peer)?;
    let raw = now
        .windows
        .iter()
        .find(|w| handles.windows.get(&w.id) == Some(&id))
        .ok_or_else(stale)?
        .id;
    let (destination, target) = match action {
        Action::Move(target) => {
            let ws = now
                .workspaces
                .iter()
                .find(|ws| handles.workspaces.get(&ws.id) == Some(&target) && target != source)
                .ok_or_else(stale)?;
            (Some(ws.clone()), Some((ws.id, target)))
        }
        _ => (None, None),
    };
    handles.bind(&mut now);
    if !now
        .windows
        .iter()
        .any(|w| w.id == id && w.workspace_id == Some(source))
    {
        return Err(stale());
    }
    let socket = backend.socket(peer)?;
    if crate::lock::holds()
        || !current()
        || !SESSION
            .locked()
            .as_ref()
            .is_some_and(|s| s.revision == revision && s.confirms(stream, raw, id, source, target))
    {
        return Err(stale());
    }
    match backend {
        Backend::Sway(_) => sway::send(socket, raw, action, destination.as_ref()),
        Backend::Hyprland(_) => hyprland::send(socket, raw, action, destination.as_ref(), lua),
    }
}
