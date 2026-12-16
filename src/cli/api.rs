//! The public JSON version is independent of the private socket protocol.
use std::process::ExitCode;

use serde_json::{Value, json};

use super::{Call, Reply, Unparsed, live, modules, ui};
use crate::sources::compositor::{self, Compositor, WindowCapture};

pub(super) const CAPABILITIES: [&str; 3] = ["api", "v1", "capabilities"];

pub(super) const USAGE: &str = "api v1 commands
api v1 capabilities
api v1 call <command> [<args>...]
  commands: list CLI usage and owning shell modules offline
  capabilities: query the running shell's modules and compositor features
  call: send a shell verb, e.g. kanade api v1 call volume status
  local commands, dmenu, activity run/wait, ui wait and local dictation setup use the regular CLI
  stdout: one JSON object with version, ok and result (call returns result.text) or error.code and error.message
  exits: 0 success, 1 failure, 2 invalid request, 3 outcome unknown (do not retry blindly)";

fn commands() -> Value {
    let commands: Vec<_> = super::commands().into_iter().map(|entry| {
        let modules: Vec<_> = super::verbs().filter(|(_, verb)| verb.name == entry.name)
            .map(|(module, _)| module.name).collect();
        json!({"name": entry.name, "about": entry.about, "usage": entry.usage, "modules": modules})
    }).collect();
    json!({"commands": commands})
}

fn features(active: Compositor, workspace: Option<&str>) -> Value {
    let capture = active.capture();
    let name = match active {
        Compositor::Niri => Some("niri"),
        Compositor::Umbriel => Some("umbriel"),
        Compositor::None => workspace,
    };
    let window = match capture.window {
        WindowCapture::Tracked => "tracked",
        WindowCapture::FixedRegion => "fixed_region",
        WindowCapture::Unavailable => "unavailable",
    };
    json!({
        "name": name,
        "workspaces": name.is_some(),
        "overview": active != Compositor::None,
        "focused_output": name.is_some(),
        "capture": {"window":window, "focused_output":capture.focused_output, "niri_actions":capture.niri_actions}
    })
}

// Only the shell knows which modules actually started and which backend it selected.
pub(crate) fn capabilities() -> Value {
    let modules: Vec<_> = modules::ALL
        .iter()
        .map(|module| json!({"name": module.name, "enabled": modules::on(module.name)}))
        .collect();
    json!({
        "shell_version": env!("CARGO_PKG_VERSION"),
        "protocol": super::PROTOCOL,
        "modules": modules,
        "compositor": features(compositor::active(), compositor::workspace_backend())
    })
}

fn error(code: &str, message: &str, exit: u8) -> (Value, u8) {
    (
        json!({"version":1, "ok":false, "error":{"code":code,"message":message}}),
        exit,
    )
}

fn success(result: Value) -> (Value, u8) {
    (json!({"version":1, "ok":true, "result":result}), 0)
}

fn response(reply: Result<Reply, String>, capabilities: bool) -> (Value, u8) {
    match reply {
        Ok(Reply::Done(text)) if capabilities => match serde_json::from_str(&text) {
            Ok(value) => success(value),
            Err(_) => error("invalid_reply", "invalid shell capabilities", 1),
        },
        Ok(Reply::Done(text)) => success(json!({"text": text})),
        Ok(Reply::Unknown(why)) => error("unknown_outcome", &why, 3),
        Ok(Reply::Refused(why)) => error(
            if why == super::LOCKED {
                "locked"
            } else {
                "refused"
            },
            &why,
            1,
        ),
        Err(why) => error(
            if why == super::NO_SHELL {
                "no_shell"
            } else {
                "ipc_error"
            },
            &why,
            1,
        ),
    }
}

fn request(arguments: &[String]) -> (Value, u8) {
    let words: Vec<_> = arguments.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["v1", "commands"] => return success(commands()),
        ["v1", "capabilities"] => {
            return response(super::call(&CAPABILITIES.map(String::from)), true);
        }
        ["v1", "call", name, ..] if *name != "api" => (),
        [version, ..] if *version != "v1" => return error("unsupported_version", "expected v1", 2),
        _ => {
            return error(
                "invalid_request",
                "expected api v1 commands, capabilities or call <command> [args...]",
                2,
            );
        }
    }
    let call = match super::parse(&words[2..]) {
        Ok((_, call)) => call,
        Err(Unparsed::Usage) => {
            return error("invalid_command", "see kanade api v1 commands for usage", 2);
        }
        Err(Unparsed::Invalid(why)) => return error("invalid_argument", &why.to_string(), 2),
    };
    match &call {
        Call::Dictate(request) if request.local() => {
            return error("local_only", "use kanade dictate directly", 2);
        }
        Call::Dmenu(_)
        | Call::Live(
            live::Request::Run { .. }
            | live::Request::Wait { .. }
            | live::Request::PressedWait { .. },
        )
        | Call::Ui(ui::Request::Wait { .. }) => {
            return error("local_only", "use the regular CLI for this operation", 2);
        }
        _ => {}
    }
    response(super::dispatch(call, &arguments[2..]), false)
}

pub(super) fn run(arguments: &[String]) -> ExitCode {
    let (value, exit) = request(arguments);
    super::print(&format!("{value}\n"), ExitCode::from(exit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_uses_the_cli_catalog_and_rejects_local_requests_before_ipc() {
        let (result, exit) = request(&["v1".into(), "commands".into()]);
        assert_eq!(exit, 0);
        assert!(
            result["result"]["commands"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == "volume" && entry["modules"] == json!(["audio"]))
        );
        for (words, code) in [
            ("v2 commands", "unsupported_version"),
            ("v1 call", "invalid_request"),
            ("v1 call api v1 capabilities", "invalid_request"),
            ("v1 call dictate key", "local_only"),
            ("v1 call volume invalid", "invalid_command"),
        ] {
            let args: Vec<_> = words.split_whitespace().map(String::from).collect();
            let (result, exit) = request(&args);
            assert_eq!(exit, 2);
            assert_eq!(result["error"]["code"], code);
        }
    }

    #[test]
    fn reply_preserves_text_and_uncertain_outcomes() {
        let text = "a\n\"b\"";
        assert_eq!(
            response(Ok(Reply::Done(text.into())), false),
            (json!({"version":1,"ok":true,"result":{"text":text}}), 0)
        );
        let (value, exit) = response(Ok(Reply::Unknown("timeout".into())), false);
        assert_eq!(exit, 3);
        assert_eq!(value["error"]["code"], "unknown_outcome");
        assert_eq!(
            response(Ok(Reply::Refused("the session is locked".into())), false).0["error"]["code"],
            "locked"
        );
    }

    #[test]
    fn capabilities_are_a_core_query_with_a_structured_reply() {
        let (module, call) = super::super::parse(&CAPABILITIES).unwrap();
        assert_eq!(module.name, modules::CORE);
        assert_eq!(call, Call::Capabilities);
        let value = json!({"modules": [], "compositor": features(Compositor::None, None)});
        assert_eq!(
            response(Ok(Reply::Done(value.to_string())), true),
            success(value)
        );
    }

    #[test]
    fn workspace_adapters_do_not_advertise_full_capture() {
        assert_eq!(
            features(Compositor::Niri, None)["capture"]["window"],
            "tracked"
        );
        assert_eq!(
            features(Compositor::Umbriel, None)["capture"]["window"],
            "fixed_region"
        );
        for backend in ["sway", "hyprland"] {
            let features = features(Compositor::None, Some(backend));
            assert_eq!(features["name"], backend);
            assert_eq!(features["workspaces"], true);
            assert_eq!(features["capture"]["window"], "unavailable");
        }
        assert_eq!(features(Compositor::None, None)["workspaces"], false);
    }
}
