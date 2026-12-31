// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the sessions of Claude Code call: their hooks, the hold on sensitive actions and the MCP routes.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::claude::{HOOK_EVENTS, STATUS_LINE};
use crate::error::{Error, Result};
use crate::language::tr;
use crate::mcp::{Hands, McpServer};
use crate::orchestrator::{MAIN_THREAD, RunActions, ThreadId};
use crate::sensitive::classify;
use crate::service::{AgentService, Permission, Requester, ScriptCall};
use crate::session_link::{AGENT_HEADER, SESSION_HEADER, THREAD_HEADER};

use super::{AppState, ServerDeps, error_response, failure, internal, parse_body, unknown_agent};

/// Holds a sensitive action of a session until the master decides. The hook classified it already,
/// and only what is worked out here is trusted.
pub(super) async fn hold_action(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
    };
    let deny = |reason: &str| {
        axum::Json(json!({ "output": { "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        } } }))
        .into_response()
    };
    let requester = match (header(AGENT_HEADER), header(THREAD_HEADER)) {
        (Some(agent_id), _) => {
            if !matches!(state.store.get_agent(agent_id), Ok(Some(_))) {
                return unknown_agent();
            }
            let is_live = header(SESSION_HEADER)
                .is_some_and(|session_id| matches!(state.service.is_live_session(agent_id, session_id), Ok(true)));
            if !is_live {
                return deny("Atlas closed this session and the work goes on in another one: do nothing more.");
            }
            Requester::Agent(agent_id.to_owned())
        }
        (None, Some(MAIN_THREAD)) => Requester::Thread(None),
        (None, Some(channel_id)) => Requester::Thread(Some(channel_id.to_owned())),
        (None, None) => return error_response(StatusCode::BAD_REQUEST, &tr!("hook invalide", "invalid hook")),
    };
    let call: Value = match serde_json::from_slice(&body) {
        Ok(call) => call,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, error.to_string()),
    };
    let text = |key: &str| call.get(key).and_then(Value::as_str).unwrap_or_default();
    let input = call.get("tool_input").cloned().unwrap_or(Value::Null);
    let Some(kind) = classify(text("tool_name"), &input, std::path::Path::new(text("cwd"))) else {
        return axum::Json(json!({ "output": null })).into_response();
    };
    let command = match input.get("command").and_then(Value::as_str) {
        Some(command) => command.to_owned(),
        None => format!("{} {input}", text("tool_name")),
    };
    match state.service.ask_permission(requester, kind, &command).await {
        Ok(Permission::Allowed) => axum::Json(json!({ "output": null })).into_response(),
        Ok(Permission::Denied(reason)) => deny(&reason),
        Err(error) => internal(error),
    }
}

/// Output of a hook, printed verbatim on stdout by the hook command.
fn hook_output(service: &AgentService, event: &str, agent_id: &str, payload: &Value) -> Result<Option<Value>> {
    let context = |event_name: &str, context: String| json!({ "hookSpecificOutput": { "hookEventName": event_name, "additionalContext": context } });
    Ok(match event {
        "stop" => service
            .on_stop(agent_id, payload)?
            .map(|reason| json!({ "decision": "block", "reason": reason })),
        "notification" => {
            service.on_idle(agent_id)?;
            None
        }
        "post-tool-use" => service
            .on_post_tool_use(agent_id)?
            .map(|broadcasts| context("PostToolUse", broadcasts)),
        "session-start" => Some(context("SessionStart", service.on_session_start(agent_id)?)),
        "user-prompt-submit" => {
            service.on_user_prompt(agent_id, payload.get("prompt").and_then(Value::as_str))?;
            None
        }
        "stop-failure" => {
            service.on_stop_failure(agent_id, payload)?;
            None
        }
        STATUS_LINE => service.on_status_line(payload)?.map(Value::from),
        _ => return Err(Error::refusal(&tr!("hook invalide", "invalid hook"))),
    })
}

pub(super) async fn run_hook(
    State(state): State<AppState>,
    Path(event): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let agent_id = headers
        .get(AGENT_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let is_known = matches!(state.store.get_agent(agent_id), Ok(Some(_)));
    let is_listened = event == STATUS_LINE || HOOK_EVENTS.contains(&event.as_str());
    if !is_known || !is_listened {
        return error_response(StatusCode::BAD_REQUEST, &tr!("hook invalide", "invalid hook"));
    }
    // A session Atlas closed, still ending its turn while the next one starts, speaks for nobody.
    let session_id = headers
        .get(SESSION_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|session_id| !session_id.is_empty());
    if let Some(session_id) = session_id
        && !matches!(state.service.is_live_session(agent_id, session_id), Ok(true))
    {
        return axum::Json(json!({ "output": null })).into_response();
    }
    let payload: Value = serde_json::from_slice(&body)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    match hook_output(&state.service, &event, agent_id, &payload) {
        Ok(output) => axum::Json(json!({ "output": output })).into_response(),
        Err(error) => failure(error, StatusCode::BAD_REQUEST),
    }
}

/// What the script of a habit asks while it runs.
pub(super) async fn answer_script(State(state): State<AppState>, Path(run_id): Path<String>, body: Bytes) -> Response {
    let call: ScriptCall = match parse_body(&body, Ok) {
        Ok(call) => call,
        Err(response) => return *response,
    };
    match state.service.answer_script(&run_id, call).await {
        Ok(Some(answer)) => axum::Json(answer).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, &tr!("exécution terminée", "this run is over")),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

async fn serve_mcp(server: McpServer, body: &Bytes) -> Response {
    let Ok(message) = serde_json::from_slice::<Value>(body) else {
        let parse_error =
            json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } });
        return (StatusCode::BAD_REQUEST, axum::Json(parse_error)).into_response();
    };
    match server.handle(message).await {
        Some(answer) => axum::Json(answer).into_response(),
        // Only notifications: nothing to answer.
        None => StatusCode::ACCEPTED.into_response(),
    }
}

#[derive(Deserialize)]
pub(super) struct AgentMcpQuery {
    session: Option<String>,
}

pub(super) async fn agent_mcp(
    State(state): State<AppState>,
    Path(agent_id): Path<String>,
    Query(query): Query<AgentMcpQuery>,
    body: Bytes,
) -> Response {
    match state.store.get_agent(&agent_id) {
        Ok(None) => unknown_agent(),
        Ok(Some(_)) => {
            serve_mcp(
                McpServer::Agent {
                    service: state.service.clone(),
                    agent_id,
                    session_id: query.session,
                },
                &body,
            )
            .await
        }
        Err(error) => internal(error),
    }
}

async fn serve_orchestrator_mcp(
    state: &ServerDeps,
    thread: ThreadId,
    actions: Option<RunActions>,
    body: &Bytes,
) -> Response {
    let hands = Hands {
        service: state.service.clone(),
        store: state.store.clone(),
        orchestrator: state.orchestrator.clone(),
        thread,
        actions,
    };
    let channel = match hands
        .thread
        .as_deref()
        .map(|id| state.store.get_channel(id))
        .transpose()
    {
        Ok(channel) => channel.flatten(),
        Err(error) => return internal(error),
    };
    let server = match channel.filter(|channel| channel.discusses.is_some()) {
        Some(discussion) => McpServer::Discussion(Box::new((hands, discussion))),
        None => McpServer::Orchestrator(hands),
    };
    serve_mcp(server, body).await
}

pub(super) async fn orchestrator_mcp(State(state): State<AppState>, body: Bytes) -> Response {
    serve_orchestrator_mcp(&state, None, None, &body).await
}

pub(super) async fn main_thread_mcp(State(state): State<AppState>, body: Bytes) -> Response {
    queued_orchestrator_mcp(state, None, body).await
}

pub(super) async fn channel_mcp(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    queued_orchestrator_mcp(state, Some(id), body).await
}

/// The tools as the runs of a thread call them: what they do is noted for the current one.
/// Refused once no run holds its place: what still calls then is being killed.
async fn queued_orchestrator_mcp(state: AppState, thread: ThreadId, body: Bytes) -> Response {
    let Some(actions) = state.orchestrator.run_actions(&thread) else {
        return StatusCode::CONFLICT.into_response();
    };
    // Stopping the run kills its client, and the handler is dropped with the connection: a call
    // under way, such as a launch, is finished apart instead of being left halfway.
    let call = tokio::spawn(async move { serve_orchestrator_mcp(&state, thread, Some(actions), &body).await });
    call.await
        .unwrap_or_else(|error| internal(Error::internal(error.to_string())))
}

/// Stateless Streamable HTTP: no stream to open with GET, no session to end with DELETE.
pub(super) async fn mcp_method_not_allowed() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}
