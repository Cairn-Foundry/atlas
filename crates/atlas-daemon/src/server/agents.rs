// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The routes on the agents: launch, lifecycle, sessions, plans and archived workflows.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::contract::{CreateAgentInput, PlanDecisionInput};
use crate::error::Result;
use crate::service::AgentService;
use crate::store::{to_agent_view, to_archived_workflow_view};

use super::{AppState, ServerDeps, failure, internal, parse_body, unknown_agent};

pub(super) async fn list_sessions(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    match state.store.get_agent(&agent_id) {
        Ok(None) => unknown_agent(),
        Ok(Some(_)) => state
            .store
            .list_sessions(&agent_id)
            .map_or_else(internal, |sessions| axum::Json(sessions).into_response()),
        Err(error) => internal(error),
    }
}

pub(super) async fn create_agent(State(state): State<AppState>, body: Bytes) -> Response {
    let input = match parse_body(&body, CreateAgentInput::validated) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.launch(input).await {
        Ok(agent) => (
            StatusCode::CREATED,
            axum::Json(to_agent_view(&agent, &state.service.catalogue())),
        )
            .into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

/// Runs an action on a known agent: 204 when done, 409 when Atlas refuses it.
fn agent_action(state: &ServerDeps, agent_id: &str, action: impl FnOnce(&AgentService) -> Result<()>) -> Response {
    match state.store.get_agent(agent_id) {
        Ok(None) => unknown_agent(),
        Ok(Some(_)) => match action(&state.service) {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => failure(error, StatusCode::CONFLICT),
        },
        Err(error) => internal(error),
    }
}

pub(super) async fn resume_agent(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    agent_action(&state, &agent_id, |service| service.resume(&agent_id, None).map(drop))
}

pub(super) async fn close_agent(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    agent_action(&state, &agent_id, |service| service.close(&agent_id))
}

pub(super) async fn archive_agent(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    agent_action(&state, &agent_id, |service| service.archive(&agent_id))
}

/// The master closes a step that addresses MR feedback without waiting for the agent.
pub(super) async fn skip_step(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    match state.store.get_agent(&agent_id) {
        Ok(None) => unknown_agent(),
        Ok(Some(_)) => match state.service.skip_step(&agent_id).await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => failure(error, StatusCode::CONFLICT),
        },
        Err(error) => internal(error),
    }
}

pub(super) async fn restore_agent(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    agent_action(&state, &agent_id, |service| service.restore(&agent_id))
}

pub(super) async fn get_archived_workflows(State(state): State<AppState>) -> Response {
    state.store.list_archived_agents().map_or_else(internal, |agents| {
        let views: Vec<_> = agents.iter().filter_map(to_archived_workflow_view).collect();
        axum::Json(views).into_response()
    })
}

/// The master approves the plan an agent submitted, or asks it for changes.
pub(super) async fn decide_plan(State(state): State<AppState>, Path(agent_id): Path<String>, body: Bytes) -> Response {
    let input: PlanDecisionInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.store.get_agent(&agent_id) {
        Ok(None) => unknown_agent(),
        Ok(Some(_)) => match state.service.decide_plan(&agent_id, input).await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
        },
        Err(error) => internal(error),
    }
}
