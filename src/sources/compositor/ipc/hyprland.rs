use super::*;
use std::io::{BufRead, Read, Write};

pub(super) fn directory() -> Option<PathBuf> {
    let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    if signature.is_empty()
        || !signature
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return None;
    }
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    runtime
        .is_absolute()
        .then(|| runtime.join("hypr").join(signature))
}
fn address(text: &str) -> Option<u64> {
    u64::from_str_radix(text.strip_prefix("0x").unwrap_or(text), 16)
        .ok()
        .filter(|id| *id != 0)
}
pub(super) fn event(reader: &mut impl BufRead, session: &Mutex<Option<Session>>) -> io::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        (&mut *reader).take(65536).read_line(&mut line)?;
        if !line.ends_with('\n') {
            return Err(invalid());
        }
        let Some((kind, data)) = line.trim_end().split_once(">>") else {
            continue;
        };
        match kind {
            "closewindow" => {
                if let Some(id) = address(data) {
                    session
                        .locked()
                        .as_mut()
                        .ok_or_else(stale)?
                        .handles
                        .windows
                        .remove(&id);
                }
            }
            "destroyworkspacev2" => {
                if let Some(id) = data.split(',').next().and_then(|id| id.parse::<i64>().ok()) {
                    session
                        .locked()
                        .as_mut()
                        .ok_or_else(stale)?
                        .handles
                        .workspaces
                        .remove(&(id as u64));
                }
            }
            "activelayout" | "submap" | "screencast" | "openlayer" | "closelayer" => continue,
            _ => {}
        }
        return Ok(());
    }
}
fn request(mut socket: UnixStream, command: &str) -> io::Result<Vec<u8>> {
    socket.write_all(command.as_bytes())?;
    let mut bytes = Vec::new();
    socket.take(MAX as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX {
        return Err(invalid());
    }
    Ok(bytes)
}
pub(super) fn snapshot(connect: impl Fn() -> io::Result<UnixStream>) -> io::Result<Seen> {
    let read = |command: &str| -> io::Result<Json> {
        serde_json::from_slice(&request(connect()?, command)?).map_err(|_| invalid())
    };
    parse(
        &read("j/monitors")?,
        &read("j/workspaces")?,
        &read("j/clients")?,
        &read("j/activewindow")?,
    )
}
fn parse(monitors: &Json, spaces: &Json, clients: &Json, active: &Json) -> io::Result<Seen> {
    let mut seen = Seen::default();
    let monitors = monitors.as_array().ok_or_else(invalid)?;
    let focus = active["address"].as_str().and_then(address);
    for ws in spaces.as_array().ok_or_else(invalid)? {
        let id = ws["id"].as_i64().ok_or_else(invalid)?;
        let name = ws["name"].as_str().ok_or_else(invalid)?;
        if name == "special" || name.starts_with("special:") || id == 0 {
            continue;
        }
        let Some(monitor) = monitors.iter().find(|m| m["name"] == ws["monitor"]) else {
            continue;
        };
        let visible = monitor["activeWorkspace"]["id"].as_i64() == Some(id);
        seen.workspaces.push(WorkspaceInfo {
            id: id as u64,
            index: u32::try_from(id).unwrap_or(u32::MAX),
            name: Some(name.to_owned()),
            output: Some(ws["monitor"].as_str().ok_or_else(invalid)?.to_owned()),
            is_active: visible,
            is_focused: visible && monitor["focused"] == true,
        });
    }
    for client in clients.as_array().ok_or_else(invalid)? {
        let Some(id) = client["address"].as_str().and_then(address) else {
            continue;
        };
        let Some(workspace) = client["workspace"]["id"].as_i64().map(|id| id as u64) else {
            continue;
        };
        if client["mapped"] == false || !seen.workspaces.iter().any(|ws| ws.id == workspace) {
            continue;
        }
        seen.windows.push(StripWindow {
            id,
            title: title(&client["title"]),
            app_id: client["class"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| client["initialClass"].as_str())
                .map(str::to_owned),
            workspace_id: Some(workspace),
            is_floating: client["floating"] == true,
            is_focused: focus == Some(id),
            is_urgent: client["urgent"] == true,
            col: Some(seen.windows.len() as u64 + 1),
            row: None,
            tile_width: client["size"][0].as_f64(),
            tile_height: client["size"][1].as_f64(),
        });
    }
    Ok(seen)
}
fn command(id: u64, action: Action, dest: Option<&WorkspaceInfo>) -> io::Result<String> {
    let selector = format!("address:0x{id:x}");
    let op = match action {
        Action::Focus => format!("focuswindow {selector}"),
        Action::Close => format!("closewindow {selector}"),
        Action::Move(_) | Action::FocusWorkspace => {
            let ws = dest.ok_or_else(stale)?;
            let target = if (ws.id as i64) > 0 {
                ws.id.to_string()
            } else {
                let name = ws.name.as_deref().ok_or_else(stale)?;
                if name.is_empty()
                    || !name
                        .chars()
                        .all(|c| c.is_alphanumeric() || " -_.".contains(c))
                {
                    return Err(unsupported());
                }
                format!("name:{name}")
            };
            if matches!(action, Action::FocusWorkspace) {
                format!("workspace {target}")
            } else {
                format!("movetoworkspacesilent {target},{selector}")
            }
        }
    };
    Ok(format!("/dispatch {op}"))
}
pub(super) fn send(
    socket: UnixStream,
    id: u64,
    action: Action,
    dest: Option<&WorkspaceInfo>,
) -> io::Result<Acted> {
    let command = command(id, action, dest)?;
    match request(socket, &command) {
        Ok(reply) if reply.trim_ascii() == b"ok" => Ok(Acted::Done),
        Ok(_) => Err(io::Error::other("Hyprland refused window action")),
        Err(e) => Ok(Acted::Unknown(e.to_string())),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn address_reuse_does_not_revive_old_handles() {
        let raw=parse(&json!([{"name":"DP-2","focused":true,"activeWorkspace":{"id":-1337}}]),&json!([{"id":-1337,"name":"notes","monitor":"DP-2"},{"id":-99,"name":"special:term","monitor":"DP-2"}]),&json!([{"address":"0xabc","workspace":{"id":-1337},"class":"foot","size":[800,600]},{"address":"0x123","workspace":{"id":-99}}]),&json!({"address":"0xabc"})).unwrap();
        assert_eq!(raw.windows.len(), 1);
        assert!(raw.windows[0].is_focused);
        assert_eq!(
            command(0xabc, Action::Move(1), Some(&raw.workspaces[0])).unwrap(),
            "/dispatch movetoworkspacesilent name:notes,address:0xabc"
        );
        let mut handles = Handles::default();
        let mut first = raw.clone();
        handles.bind(&mut first);
        let mut next = raw.clone();
        handles.bind(&mut next);
        assert_eq!(first, next);
        let target = fresh();
        handles.workspaces.insert(9, target);
        let (socket, _other) = UnixStream::pair().unwrap();
        let session = Mutex::new(Some(Session {
            stream: 42,
            peer: socket_peercred(&socket).unwrap(),
            handles,
            seen: first.clone(),
        }));
        let id = first.windows[0].id;
        let source = first.workspaces[0].id;
        let can_close = || {
            session
                .locked()
                .as_ref()
                .unwrap()
                .confirms(42, 0xabc, id, source, None)
        };
        let can_move = |stream, workspace| {
            session.locked().as_ref().unwrap().confirms(
                stream,
                0xabc,
                id,
                workspace,
                Some((9, target)),
            )
        };
        assert!(can_move(42, source));
        assert!(!can_move(43, source));
        assert!(!can_move(42, target));
        event(&mut &b"destroyworkspacev2>>9,9\n"[..], &session).unwrap();
        assert!(!can_move(42, source));
        assert!(can_close());
        event(&mut &b"closewindow>>abc\n"[..], &session).unwrap();
        // The old snapshot is still visible while the listener refreshes.
        assert!(!can_close());
        let mut next = raw;
        session
            .locked()
            .as_ref()
            .unwrap()
            .handles
            .clone()
            .bind(&mut next);
        assert_ne!(first.windows[0].id, next.windows[0].id);
        assert_eq!(first.workspaces, next.workspaces);
    }
}
