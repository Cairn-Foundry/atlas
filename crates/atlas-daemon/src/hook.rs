// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The `hook` command: what Claude Code runs for the hooks of an agent session. It reads the hook
//! payload on stdin, asks the daemon what to do and prints its answer for Claude Code. It never
//! fails the agent: if the daemon is unreachable the hook stays silent. Only the one that holds a
//! sensitive action fails then, so the action does not run.

use std::path::Path;
use std::time::Duration;

use atlas_link::{Request, send};
use serde_json::Value;

use crate::claude::{PERMISSION_HOOK, PERMISSION_WAIT};
use crate::sensitive::classify;
use crate::session_link::{
    AGENT_HEADER, AGENT_VARIABLE, HOOKS, PERMISSION_ROUTE, SESSION_HEADER, SESSION_VARIABLE, THREAD_HEADER,
    THREAD_VARIABLE, TOKEN_VARIABLE, URL_VARIABLE,
};

const HOOK_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether `event` is the one that asks before an action, answered by `ask_permission`.
pub fn is_permission(event: &str) -> bool {
    event == PERMISSION_HOOK
}

/// Asks the daemon about the tool call of `payload` when it is a sensitive one, and waits for the
/// master. What Claude Code must read to refuse it, none to let it run; the error is why nobody
/// could be asked, and the action must not run.
pub fn ask_permission(environment: impl Fn(&str) -> Option<String>, payload: &str) -> Result<Option<String>, String> {
    let call: Value = serde_json::from_str(payload).map_err(|error| error.to_string())?;
    let text = |key: &str| call.get(key).and_then(Value::as_str).unwrap_or_default();
    let input = call.get("tool_input").unwrap_or(&Value::Null);
    // Told here, so the ordinary work of a session never waits for the daemon.
    if classify(text("tool_name"), input, Path::new(text("cwd"))).is_none() {
        return Ok(None);
    }
    let variable = |name: &str| environment(name).filter(|value| !value.is_empty());
    let (Some(url), Some(token)) = (variable(URL_VARIABLE), variable(TOKEN_VARIABLE)) else {
        return Err("this session is not one of Atlas".to_owned());
    };
    let session_id = variable(SESSION_VARIABLE).unwrap_or_default();
    let (agent_id, thread) = (variable(AGENT_VARIABLE), variable(THREAD_VARIABLE));
    let headers: Vec<(&str, &str)> = match (&agent_id, &thread) {
        (Some(agent_id), _) => vec![(AGENT_HEADER, agent_id), (SESSION_HEADER, &session_id)],
        (None, Some(thread)) => vec![(THREAD_HEADER, thread)],
        (None, None) => return Err("this session is not one of Atlas".to_owned()),
    };
    let request = Request {
        method: "POST",
        path: PERMISSION_ROUTE,
        token: Some(&token),
        headers: &headers,
        body: Some(payload),
    };
    let port = atlas_link::port_of(&url).map_err(|error| error.to_string())?;
    let response = send(port, &request, PERMISSION_WAIT).map_err(|error| error.to_string())?;
    if response.status != 200 {
        return Err(format!("Atlas answered {}", response.status));
    }
    let body: Value = serde_json::from_str(&response.body).map_err(|error| error.to_string())?;
    match body.get("output") {
        // Only an explicit answer lets the action run.
        Some(Value::Null) => Ok(None),
        Some(output) => Ok(Some(output.to_string())),
        None => Err("unreadable answer of Atlas".to_owned()),
    }
}

/// What the daemon wants Claude Code to read for `event`; none when it has nothing to say or cannot be asked.
pub fn run_hook(event: &str, environment: impl Fn(&str) -> Option<String>, payload: &str) -> Option<String> {
    let url = environment(URL_VARIABLE)?;
    let agent_id = environment(AGENT_VARIABLE)?;
    let token = environment(TOKEN_VARIABLE)?;
    if event.is_empty() {
        return None;
    }
    let path = format!("{HOOKS}{event}");
    let session_id = environment(SESSION_VARIABLE).unwrap_or_default();
    let request = Request {
        method: "POST",
        path: &path,
        token: Some(&token),
        headers: &[(AGENT_HEADER, &agent_id), (SESSION_HEADER, &session_id)],
        body: Some(if payload.trim().is_empty() { "{}" } else { payload }),
    };
    let response = send(atlas_link::port_of(&url).ok()?, &request, HOOK_TIMEOUT).ok()?;
    if response.status != 200 {
        return None;
    }
    let body: Value = serde_json::from_str(&response.body).ok()?;
    match body.get("output")? {
        Value::Null => None,
        // The status line is shown as it is.
        Value::String(text) => Some(text.clone()),
        output => serde_json::to_string(output).ok(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener};

    use super::*;

    /// A daemon that answers one hook with `body` and hands back the request it received.
    fn daemon_answering(status_line: &'static str, body: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut received = Vec::new();
            let mut buffer = [0_u8; 2048];
            while !String::from_utf8_lossy(&received).contains("\r\n\r\n{") {
                let count = stream.read(&mut buffer).expect("read");
                if count == 0 {
                    break;
                }
                received.extend_from_slice(&buffer[..count]);
            }
            let response = format!("{status_line}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            stream.write_all(response.as_bytes()).expect("write");
            String::from_utf8_lossy(&received).into_owned()
        });
        (port, handle)
    }

    fn environment(port: u16) -> impl Fn(&str) -> Option<String> {
        move |name| match name {
            URL_VARIABLE => Some(format!("http://127.0.0.1:{port}")),
            AGENT_VARIABLE => Some("agent-1".to_owned()),
            TOKEN_VARIABLE => Some("secret".to_owned()),
            SESSION_VARIABLE => Some("session-1".to_owned()),
            _ => None,
        }
    }

    #[test]
    fn prints_what_the_daemon_answers_for_claude_code() {
        let (port, daemon) = daemon_answering(
            "HTTP/1.1 200 OK",
            r#"{"output":{"decision":"block","reason":"continue"}}"#,
        );
        let output = run_hook("stop", environment(port), "  ");
        assert_eq!(output.as_deref(), Some(r#"{"decision":"block","reason":"continue"}"#));
        let request = daemon.join().expect("daemon");
        assert!(request.starts_with("POST /hooks/stop HTTP/1.1\r\n"), "{request}");
        assert!(request.contains("Authorization: Bearer secret\r\n") && request.contains("X-Atlas-Agent: agent-1\r\n"));
        assert!(request.contains("X-Atlas-Session: session-1\r\n"));
        assert!(request.ends_with("\r\n\r\n{}"));
    }

    #[test]
    fn prints_the_status_line_without_quotes() {
        let (port, _) = daemon_answering("HTTP/1.1 200 OK", r#"{"output":"Atlas - 5 h: 42%"}"#);
        let output = run_hook("status-line", environment(port), "{}");
        assert_eq!(output.as_deref(), Some("Atlas - 5 h: 42%"));
    }

    #[test]
    fn stays_silent_when_the_daemon_has_nothing_to_say_or_refuses() {
        let (quiet, _) = daemon_answering("HTTP/1.1 200 OK", r#"{"output":null}"#);
        assert_eq!(run_hook("notification", environment(quiet), "{}"), None);
        let (refusing, _) = daemon_answering("HTTP/1.1 401 Unauthorized", r#"{"error":"jeton manquant"}"#);
        assert_eq!(run_hook("stop", environment(refusing), "{}"), None);
    }

    fn call(command: &str) -> String {
        serde_json::json!({ "tool_name": "Bash", "tool_input": { "command": command }, "cwd": "/work" }).to_string()
    }

    #[test]
    fn lets_an_ordinary_action_run_without_asking_and_a_sensitive_one_only_once_allowed() {
        assert_eq!(ask_permission(|_| None, &call("cargo test")), Ok(None));
        let (allowing, daemon) = daemon_answering("HTTP/1.1 200 OK", r#"{"output":null}"#);
        assert_eq!(ask_permission(environment(allowing), &call("gh pr merge 1")), Ok(None));
        assert!(
            daemon
                .join()
                .expect("daemon")
                .starts_with("POST /hooks/pre-tool-use HTTP/1.1\r\n")
        );
        let (refusing, _) = daemon_answering("HTTP/1.1 200 OK", r#"{"output":{"denied":true}}"#);
        assert_eq!(
            ask_permission(environment(refusing), &call("gh pr merge 1")),
            Ok(Some(r#"{"denied":true}"#.to_owned()))
        );
    }

    #[test]
    fn fails_a_sensitive_action_nobody_could_allow() {
        let sensitive = call("gh pr merge 1");
        assert!(ask_permission(|_| None, &sensitive).is_err());
        let (failing, _) = daemon_answering("HTTP/1.1 500 Internal Server Error", r#"{"error":"x"}"#);
        assert!(ask_permission(environment(failing), &sensitive).is_err());
        let (unreadable, _) = daemon_answering("HTTP/1.1 200 OK", "{}");
        assert!(ask_permission(environment(unreadable), &sensitive).is_err());
        assert!(ask_permission(environment(1), "not json").is_err());
    }

    #[test]
    fn stays_silent_outside_an_atlas_session_or_without_a_daemon() {
        assert_eq!(run_hook("stop", |_| None, "{}"), None);
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .expect("bind")
            .local_addr()
            .expect("address")
            .port();
        assert_eq!(run_hook("stop", environment(free), "{}"), None);
        assert_eq!(run_hook("", environment(free), "{}"), None);
    }
}
