use super::*;
use std::io::{Read, Write};

fn frame(reader: &mut impl Read) -> io::Result<(u32, Vec<u8>)> {
    let mut header = [0; 14];
    reader.read_exact(&mut header)?;
    let [m0, m1, m2, m3, m4, m5, l0, l1, l2, l3, k0, k1, k2, k3] = header;
    let len = u32::from_ne_bytes([l0, l1, l2, l3]) as usize;
    if &[m0, m1, m2, m3, m4, m5] != b"i3-ipc" || len > MAX {
        return Err(invalid());
    }
    let kind = u32::from_ne_bytes([k0, k1, k2, k3]);
    let mut payload = vec![0; len];
    reader.read_exact(&mut payload)?;
    Ok((kind, payload))
}
fn request(socket: &mut UnixStream, kind: u32, body: &str) -> io::Result<Json> {
    let mut bytes = b"i3-ipc".to_vec();
    bytes.extend((body.len() as u32).to_ne_bytes());
    bytes.extend(kind.to_ne_bytes());
    bytes.extend(body.as_bytes());
    socket.write_all(&bytes)?;
    let (reply, data) = frame(socket)?;
    if reply != kind {
        return Err(invalid());
    }
    serde_json::from_slice(&data).map_err(|_| invalid())
}
pub(super) fn subscribe(socket: &mut UnixStream) -> io::Result<()> {
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.set_write_timeout(Some(TIMEOUT))?;
    if request(socket, 2, r#"["workspace","window","output","shutdown"]"#)?["success"] != true {
        return Err(invalid());
    }
    socket.set_read_timeout(None)
}
pub(super) fn event(reader: &mut impl Read) -> io::Result<()> {
    let (kind, _) = frame(reader)?;
    if kind & (1 << 31) == 0 || kind == (1 << 31 | 6) {
        return Err(invalid());
    }
    Ok(())
}
pub(super) fn snapshot(mut socket: UnixStream) -> io::Result<Seen> {
    parse(&request(&mut socket, 1, "")?, &request(&mut socket, 4, "")?)
}
fn parse(spaces: &Json, tree: &Json) -> io::Result<Seen> {
    let mut seen = Seen::default();
    for ws in spaces.as_array().ok_or_else(invalid)? {
        let name = ws["name"].as_str().ok_or_else(invalid)?;
        let output = ws["output"].as_str().ok_or_else(invalid)?;
        if output == "__i3" || name.starts_with("__") {
            continue;
        }
        seen.workspaces.push(WorkspaceInfo {
            id: ws["id"].as_u64().ok_or_else(invalid)?,
            name: Some(name.into()),
            output: Some(output.into()),
            index: ws["num"]
                .as_u64()
                .and_then(|v| v.try_into().ok())
                .unwrap_or(u32::MAX),
            is_active: ws["visible"] == true,
            is_focused: ws["focused"] == true,
        });
    }
    if !tree["nodes"].is_array() {
        return Err(invalid());
    }
    visit(tree, None, false, &mut seen);
    Ok(seen)
}
fn visit(node: &Json, mut workspace: Option<u64>, floating: bool, seen: &mut Seen) {
    let kind = node["type"].as_str();
    if kind == Some("workspace") {
        workspace = node["id"]
            .as_u64()
            .filter(|id| seen.workspaces.iter().any(|ws| ws.id == *id));
    }
    if let Some(ws) = workspace
        && matches!(kind, Some("con" | "floating_con"))
        && let Some(id) = node["id"].as_u64()
        && (node["pid"].is_number()
            || node["window"].is_number()
            || node["app_id"].is_string()
            || node["shell"].is_string())
    {
        seen.windows.push(StripWindow {
            id,
            title: title(&node["name"]),
            app_id: node["app_id"]
                .as_str()
                .or_else(|| node["window_properties"]["class"].as_str())
                .map(str::to_owned),
            workspace_id: Some(ws),
            is_floating: floating,
            is_focused: node["focused"] == true,
            is_urgent: node["urgent"] == true,
            col: Some(seen.windows.len() as u64 + 1),
            row: None,
            tile_width: node["rect"]["width"].as_f64(),
            tile_height: node["rect"]["height"].as_f64(),
        });
    }
    for field in ["nodes", "floating_nodes"] {
        if let Some(children) = node[field].as_array() {
            for child in children {
                visit(
                    child,
                    workspace,
                    floating || field == "floating_nodes",
                    seen,
                );
            }
        }
    }
}
fn command(id: u64, action: Action, dest: Option<&WorkspaceInfo>) -> io::Result<String> {
    let op = match action {
        Action::Focus => "focus".to_owned(),
        Action::Close => "kill".to_owned(),
        Action::Move(_) | Action::FocusWorkspace => {
            let name = dest.and_then(|ws| ws.name.as_deref()).ok_or_else(stale)?;
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_alphanumeric() || " -_.:".contains(c))
            {
                return Err(unsupported());
            }
            if matches!(action, Action::FocusWorkspace) {
                return Ok(format!(r#"workspace --no-auto-back-and-forth "{name}""#));
            }
            format!(r#"move container to workspace "{name}""#)
        }
    };
    Ok(format!("[con_id={id}] {op}"))
}
pub(super) fn send(
    mut socket: UnixStream,
    id: u64,
    action: Action,
    dest: Option<&WorkspaceInfo>,
) -> io::Result<Acted> {
    let command = command(id, action, dest)?;
    match request(&mut socket, 0, &command) {
        Ok(reply) if reply[0]["success"] == true => Ok(Acted::Done),
        Ok(_) => Err(io::Error::other("Sway refused window action")),
        Err(e) => Ok(Acted::Unknown(e.to_string())),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn nested_and_floating_views_use_the_workspace_and_never_the_parent() {
        let mut seen=parse(&json!([{"id":3,"name":"2: work","num":2,"output":"DP-1","focused":true,"visible":true}]),&json!({"nodes":[{"type":"workspace","id":3,"nodes":[{"type":"con","id":9,"nodes":[{"type":"con","id":10,"app_id":"foot","focused":true}]}],"floating_nodes":[{"type":"floating_con","id":11,"window":42,"window_properties":{"class":"App"},"urgent":true}]}]})).unwrap();
        complete(&mut seen);
        assert_eq!(seen.windows.len(), 2);
        assert_eq!(seen.focused_window.unwrap().id, 10);
        assert!(seen.windows[1].is_floating);
        assert_eq!(seen.windows[1].app_id.as_deref(), Some("App"));
        assert_eq!(seen.urgent[0].id, 3);
        assert_eq!(
            command(11, Action::Close, None).unwrap(),
            "[con_id=11] kill"
        );
        let ws = &mut seen.workspaces[0];
        assert!(
            command(10, Action::Move(3), Some(ws))
                .unwrap()
                .ends_with(r#""2: work""#)
        );
        ws.name = Some("1; kill".into());
        assert!(command(10, Action::Move(3), Some(ws)).is_err());
    }
    #[test]
    fn refuses_oversized_frame_before_allocation() {
        let mut bytes = b"i3-ipc".to_vec();
        bytes.extend(u32::MAX.to_ne_bytes());
        bytes.extend(4u32.to_ne_bytes());
        assert_eq!(
            frame(&mut bytes.as_slice()).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
