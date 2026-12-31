// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Who may call the daemon: the hosts and origins it answers and the secrets its routes ask for.

use atlas_link::routes;
use axum::extract::{Request, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_REQUEST_METHOD, AUTHORIZATION, HOST, ORIGIN, VARY,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::language::tr;
use crate::session_link::{AGENT_HEADER, AGENT_MCP, HOOKS, ORCHESTRATOR_MCP, PERMISSION_ROUTE, SCRIPTS, THREAD_HEADER};

use super::{AppState, error_response};

const LOCAL_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];
/// Hosts of the pages allowed to call the daemon: the desktop shell (`tauri://localhost`, or
/// `http://tauri.localhost` on Windows) and the Vite server it loads in development.
const PAGE_HOSTS: [&str; 4] = ["127.0.0.1", "localhost", "[::1]", "tauri.localhost"];
const TOKEN_PARAMETER: &str = "token";
const ALLOWED_HEADERS: HeaderValue = HeaderValue::from_static("authorization, content-type");
const ALLOWED_METHODS: HeaderValue = HeaderValue::from_static("GET, POST, DELETE");

pub(super) fn hostname(authority: &str) -> &str {
    match authority.find(']') {
        Some(end) if authority.starts_with('[') => &authority[..=end],
        _ => authority.split(':').next().unwrap_or_default(),
    }
}

fn is_local_host(headers: &HeaderMap) -> bool {
    headers
        .get(HOST)
        .and_then(|host| host.to_str().ok())
        .is_some_and(|host| LOCAL_HOSTS.contains(&hostname(host)))
}

/// Whether the request comes from the page of the desktop shell, or from no page at all (a local program).
fn is_shell_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(ORIGIN) else {
        return true;
    };
    origin
        .to_str()
        .ok()
        .and_then(|origin| origin.split_once("://"))
        .is_some_and(|(_, authority)| PAGE_HOSTS.contains(&hostname(authority.split('/').next().unwrap_or_default())))
}

/// The secret of one agent's sessions. It opens that agent's hooks and MCP endpoint and nothing
/// else, so an agent, or a script it runs, can neither act as the master nor as another agent.
pub(crate) fn agent_token(token: &str, agent_id: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("atlas-agent\n{token}\n{agent_id}"))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The secret of the sessions of the orchestrator. It opens their tools and the hook that holds
/// their sensitive actions, and nothing else: a session that reads something hostile can neither
/// answer a card nor change a setting as the master.
pub(crate) fn orchestrator_token(token: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("atlas-orchestrator\n{token}"))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The secret of one run of the script of a habit. It opens what that run may ask, and nothing else.
pub(crate) fn script_token(token: &str, run_id: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("atlas-script\n{token}\n{run_id}"))
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Compares two secrets in a time that does not tell how much of a guess was right.
pub(super) fn is_same_secret(given: &str, expected: &str) -> bool {
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |difference, (left, right)| difference | (left ^ right))
            == 0
}

fn bearer(request: &Request) -> Option<&str> {
    request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
}

/// Whether the request carries the secret of the agent it is about, on a route an agent session calls.
fn holds_agent_token(request: &Request, token: &str) -> bool {
    let path = request.uri().path();
    let agent_id = if let Some(agent_id) = path.strip_prefix(AGENT_MCP) {
        Some(agent_id)
    } else if path.starts_with(HOOKS) {
        request
            .headers()
            .get(AGENT_HEADER)
            .and_then(|value| value.to_str().ok())
    } else {
        None
    };
    agent_id.is_some_and(|agent_id| {
        !agent_id.is_empty()
            && !agent_id.contains('/')
            && bearer(request) == Some(agent_token(token, agent_id).as_str())
    })
}

/// Whether the request carries the secret of the orchestrator, on a route its sessions call.
fn holds_orchestrator_token(request: &Request, token: &str) -> bool {
    let path = request.uri().path();
    let is_allowed = path
        .strip_prefix(ORCHESTRATOR_MCP)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        || (path == PERMISSION_ROUTE
            && request.headers().contains_key(THREAD_HEADER)
            && !request.headers().contains_key(AGENT_HEADER));
    is_allowed && bearer(request).is_some_and(|given| is_same_secret(given, &orchestrator_token(token)))
}

/// Whether the request carries the secret of the run of a script it is about.
fn holds_script_token(request: &Request, token: &str) -> bool {
    let run_id = request.uri().path().strip_prefix(SCRIPTS);
    let given = bearer(request);
    run_id.is_some_and(|id| given.is_some_and(|given| is_same_secret(given, &script_token(token, id))))
}

fn holds_token(request: &Request, token: &str) -> bool {
    if bearer(request).is_some_and(|given| is_same_secret(given, token)) {
        return true;
    }
    // A page cannot set a header on a WebSocket: the shell gives the token in the address instead.
    let uri = request.uri();
    uri.path().starts_with(routes::EVENTS)
        && uri.query().is_some_and(|query| {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .any(|(name, value)| name == TOKEN_PARAMETER && is_same_secret(value, token))
        })
}

fn missing_token() -> Response {
    error_response(StatusCode::UNAUTHORIZED, &tr!("jeton manquant", "missing token"))
}

/// Refuses what does not come from this machine: a request that does not target localhost (DNS
/// rebinding), and one sent by a page of another website, which a browser lets through to
/// 127.0.0.1 without asking (a form or a `fetch` with a plain body). The page of the shell is of
/// another origin than the daemon, so its requests are answered with the headers a webview asks for.
pub(super) async fn local_only(request: Request, next: Next) -> Response {
    if !is_local_host(request.headers()) {
        return error_response(StatusCode::FORBIDDEN, &tr!("hôte refusé", "host refused"));
    }
    if !is_shell_origin(request.headers()) {
        return error_response(StatusCode::FORBIDDEN, &tr!("origine refusée", "origin refused"));
    }
    let origin = request.headers().get(ORIGIN).cloned();
    let is_preflight =
        request.method() == Method::OPTIONS && request.headers().contains_key(ACCESS_CONTROL_REQUEST_METHOD);
    let mut response = if is_preflight {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };
    if let Some(origin) = origin {
        let headers = response.headers_mut();
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(ACCESS_CONTROL_ALLOW_HEADERS, ALLOWED_HEADERS);
        headers.insert(ACCESS_CONTROL_ALLOW_METHODS, ALLOWED_METHODS);
        headers.insert(VARY, HeaderValue::from_static("origin"));
    }
    response
}

/// Refuses a client that does not hold the shared secret of this machine.
pub(super) async fn token_only(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let is_allowed = holds_token(&request, &state.token)
        || holds_agent_token(&request, &state.token)
        || holds_orchestrator_token(&request, &state.token)
        || holds_script_token(&request, &state.token);
    if !is_allowed {
        return missing_token();
    }
    next.run(request).await
}
