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
                    let mut state = session.locked();
                    let s = state.as_mut().ok_or_else(stale)?;
                    s.handles.windows.remove(&id);
                    s.revision = fresh();
                }
            }
            "destroyworkspacev2" => {
                if let Some(id) = data.split(',').next().and_then(|id| id.parse::<i64>().ok()) {
                    let mut state = session.locked();
                    let s = state.as_mut().ok_or_else(stale)?;
                    s.handles.workspaces.remove(&(id as u64));
                    s.revision = fresh();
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
pub(super) fn uses_lua(socket: UnixStream) -> io::Result<bool> {
    let status = request(socket, "j/status")?;
    // Older Hyprland releases return plain text for an unknown command.
    Ok(serde_json::from_slice::<Json>(&status).is_ok_and(|s| s["configProvider"] == "lua"))
}
fn command(id: u64, action: Action, dest: Option<&WorkspaceInfo>, lua: bool) -> io::Result<String> {
    let selector = format!("address:0x{id:x}");
    let op = match action {
        Action::Focus if lua => format!(r#"hl.dsp.focus({{window="{selector}"}})"#),
        Action::Close if lua => format!(r#"hl.dsp.window.close({{window="{selector}"}})"#),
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
                if lua {
                    format!(r#""name:{name}""#)
                } else {
                    format!("name:{name}")
                }
            };
            match (lua, matches!(action, Action::FocusWorkspace)) {
                (true, true) => format!("hl.dsp.focus({{workspace={target}}})"),
                (true, false) => format!(
                    r#"hl.dsp.window.move({{window="{selector}",workspace={target},follow=false}})"#
                ),
                (false, true) => format!("workspace {target}"),
                (false, false) => format!("movetoworkspacesilent {target},{selector}"),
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
    lua: bool,
) -> io::Result<Acted> {
    let command = command(id, action, dest, lua)?;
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
    fn lua_dispatch_uses_explicit_targets() {
        let (client, mut server) = UnixStream::pair().unwrap();
        server.write_all(br#"{"configProvider":"lua"}"#).unwrap();
        server.shutdown(std::net::Shutdown::Write).unwrap();
        assert!(uses_lua(client).unwrap());
        let mut query = [0; 8];
        server.read_exact(&mut query).unwrap();
        assert_eq!(&query, b"j/status");
        assert_eq!(
            command(0xabc, Action::Focus, None, true).unwrap(),
            r#"/dispatch hl.dsp.focus({window="address:0xabc"})"#
        );
        assert_eq!(
            command(0xabc, Action::Close, None, true).unwrap(),
            r#"/dispatch hl.dsp.window.close({window="address:0xabc"})"#
        );
        let mut seen = parse(
            &json!([{"name":"DP"}]),
            &json!([{"id":3,"name":"3","monitor":"DP"}]),
            &json!([]),
            &json!({}),
        )
        .unwrap();
        let ws = &mut seen.workspaces[0];
        assert_eq!(
            command(3, Action::FocusWorkspace, Some(ws), true).unwrap(),
            "/dispatch hl.dsp.focus({workspace=3})"
        );
        assert_eq!(
            command(0xabc, Action::Move(3), Some(ws), true).unwrap(),
            r#"/dispatch hl.dsp.window.move({window="address:0xabc",workspace=3,follow=false})"#
        );
        ws.id = (-1i64) as u64;
        ws.name = Some(r#"notes"})"#.into());
        assert!(command(0xabc, Action::Move(3), Some(ws), true).is_err());
    }

    #[test]
    fn queued_close_invalidates_dispatch_and_discards_in_flight_refresh() {
        let raw = parse(
            &json!([{"name":"DP"}]),
            &json!([{"id":1,"name":"1","monitor":"DP"}]),
            &json!([{"address":"0xabc","workspace":{"id":1}}]),
            &json!({}),
        )
        .unwrap();
        let (events, writer) = UnixStream::pair().unwrap();
        let session = Mutex::new(Some(Session {
            stream: 42,
            revision: fresh(),
            peer: socket_peercred(&events).unwrap(),
            handles: Handles::default(),
            seen: Seen::default(),
        }));
        let first = refresh(&session, || Ok(raw.clone()), true)
            .unwrap()
            .unwrap();
        let id = first.windows[0].id;
        let source = first.workspaces[0].id;
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        std::thread::scope(|scope| {
            let mut writer = writer;
            scope.spawn(|| drain(&Backend::Hyprland(PathBuf::new()), &events, &session, tx));
            let delayed = refresh(
                &session,
                || {
                    writer.write_all(b"activewindow>>foot,term\nclosewindow>>abc\n")?;
                    rx.recv_timeout(TIMEOUT).unwrap();
                    rx.recv_timeout(TIMEOUT).unwrap();
                    assert!(
                        !session
                            .locked()
                            .as_ref()
                            .unwrap()
                            .confirms(42, 0xabc, id, source, None)
                    );
                    let mut replacement = raw.clone();
                    replacement.windows[0].title = "replacement".into();
                    Ok(replacement)
                },
                false,
            )
            .unwrap();
            assert!(delayed.is_none());
            let next = refresh(&session, || Ok(raw), false).unwrap().unwrap();
            assert_ne!(next.windows[0].id, id);
            assert_eq!(next.workspaces, first.workspaces);
        });
    }

    #[test]
    fn address_reuse_does_not_revive_old_handles() {
        let raw=parse(&json!([{"name":"DP-2","focused":true,"activeWorkspace":{"id":-1337}}]),&json!([{"id":-1337,"name":"notes","monitor":"DP-2"},{"id":-99,"name":"special:term","monitor":"DP-2"}]),&json!([{"address":"0xabc","workspace":{"id":-1337},"class":"foot","size":[800,600]},{"address":"0x123","workspace":{"id":-99}}]),&json!({"address":"0xabc"})).unwrap();
        assert_eq!(raw.windows.len(), 1);
        assert!(raw.windows[0].is_focused);
        assert_eq!(
            command(0xabc, Action::Move(1), Some(&raw.workspaces[0]), false).unwrap(),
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
            revision: fresh(),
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
