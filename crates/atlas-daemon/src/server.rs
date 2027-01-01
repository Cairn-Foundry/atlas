// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The HTTP API and the WebSockets of the daemon, on the loopback interface only.
//!
//! The daemon serves no page: the desktop client holds the token every route but the health check
//! asks for.

mod access;
mod agents;
mod sessions;
mod sockets;
mod threads;

use std::sync::Arc;

use atlas_link::routes;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Local;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use tokio::sync::Notify;

use crate::contract::{
    BrickCacheTtlInput, BrickEnabledInput, BrickInput, BrickSummary, CardState, DAEMON_NAME, DAEMON_VERSION,
    DaemonHealth, ForgeAccountInput, Issue, JiraInput, LanguageInput, ProjectFolderInput, ProjectSummary, Snapshot,
    ToolView, UsageReport, parse_repo_note,
};
use crate::error::{Error, Result};
use crate::language::tr;
use crate::orchestrator::Orchestrator;
use crate::service::AgentService;
use crate::session_link::{
    AGENT_MCP, CHANNEL_MCP, HOOKS, MAIN_THREAD_MCP, ORCHESTRATOR_MCP, PERMISSION_ROUTE, SCRIPTS,
};
use crate::store::Store;
use crate::tools::ToolsProbe;
use crate::usage;

pub(crate) use access::{agent_token, orchestrator_token, script_token};
use access::{local_only, token_only};
use agents::{
    archive_agent, close_agent, create_agent, decide_plan, get_archived_workflows, list_sessions, restore_agent,
    resume_agent, skip_step,
};
use sessions::{
    agent_mcp, answer_script, channel_mcp, hold_action, main_thread_mcp, mcp_method_not_allowed, orchestrator_mcp,
    run_hook,
};
use sockets::{open_factory_socket, open_terminal_socket};
use threads::{
    address_delivery, answer_card, answer_thread, approve_delivery, archive_channel, await_colleague, cancel_launch,
    change_habit, close_environment, comment_task, correct_decision, decide_catalogue_change, decide_task,
    delete_channel, discuss_delivery, fix_findings, get_archived_channels, get_channel_deletion, get_channel_thread,
    get_delivery, get_delivery_file, get_delivery_jobs, get_delivery_pictures, get_main_thread, get_review_threads,
    get_triage, give_verdict, merge_deliveries, open_channel, open_environment, post_message, refresh_deliveries,
    remove_habit, rename_channel, reopen_channel, reset_orchestrator, resolve_conflicts, review_delivery,
    set_merge_options, set_onboarding, set_setting, set_triage, start_launch, stop_orchestrator_run, undo_message,
    withdraw_message, write_habit, write_task,
};

pub struct ServerDeps {
    pub store: Store,
    pub service: AgentService,
    pub orchestrator: Orchestrator,
    /// Secret of the user, held by the desktop shell and the orchestrator; keeps other local
    /// programs and any browser out. The agents get one derived from it (`agent_token`).
    pub token: String,
    /// Told when a client that owns the token asks the daemon to stop, such as the desktop shell.
    pub stop: Arc<Notify>,
    /// The tools of the machine the settings show, checked each time they are asked.
    pub tools: Arc<dyn ToolsProbe>,
}

type AppState = Arc<ServerDeps>;

fn error_response(status: StatusCode, error: impl serde::Serialize) -> Response {
    (status, axum::Json(json!({ "error": error }))).into_response()
}

fn unknown_agent() -> Response {
    error_response(StatusCode::NOT_FOUND, &tr!("agent inconnu", "unknown agent"))
}

/// Answers an expected refusal with `status` and its message; anything else is a bug and answers 500.
fn failure(error: Error, status: StatusCode) -> Response {
    match error {
        Error::Refusal(message) => error_response(status, message),
        Error::Internal(message) => {
            tracing::error!("{message}");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, message)
        }
    }
}

fn internal(error: Error) -> Response {
    failure(error, StatusCode::INTERNAL_SERVER_ERROR)
}

/// The JSON body of a request as `T`, checked by `validate`; the issues answer 400.
fn parse_body<T: DeserializeOwned>(
    body: &Bytes,
    validate: impl FnOnce(T) -> std::result::Result<T, Vec<Issue>>,
) -> std::result::Result<T, Box<Response>> {
    let parsed: T = serde_json::from_slice(body).map_err(|error| {
        Box::new(error_response(
            StatusCode::BAD_REQUEST,
            vec![Issue::new("", error.to_string())],
        ))
    })?;
    validate(parsed).map_err(|issues| Box::new(error_response(StatusCode::BAD_REQUEST, issues)))
}

fn snapshot(state: &ServerDeps) -> Result<Snapshot> {
    let language = crate::language::current();
    let main = state.orchestrator.thread(&None, None)?;
    let mut cards = state.store.open_cards()?;
    cards.extend(main.cards.into_iter().filter(|card| card.state != CardState::Open));
    Ok(Snapshot {
        language,
        bricks: state
            .service
            .catalogue()
            .values()
            .map(|brick| BrickSummary {
                id: brick.id.clone(),
                name: brick.label_name(language).to_owned(),
                description: brick.label_description(language).to_owned(),
                effort: brick.effort,
                cache_ttl: brick.watch.is_none().then(|| brick.effective_cache_ttl()),
                is_disabled: brick.is_disabled,
                is_watch: brick.watch.is_some(),
                max_passes: brick.max_passes,
                fixed_by: brick.fixed_by.clone(),
            })
            .collect(),
        projects: state
            .service
            .projects()
            .list()?
            .into_iter()
            .map(|repo| ProjectSummary {
                name: repo.name,
                path: repo.path,
            })
            .collect(),
        agents: state.service.views()?,
        channels: state.service.channel_views(false)?,
        archived_channel_count: state.service.archived_channel_count()?,
        messages: main.messages,
        cards,
        activities: state.orchestrator.activities(),
        tasks: state.service.task_views()?,
        habits: state.service.habit_views()?,
        quota: state.service.quota_view()?,
        deliveries: state.service.delivery_views()?,
        approval_record: state.service.approval_record()?,
        onboarding: state.service.onboarding_step()?,
        settings: state.service.setting_views()?,
        is_keeping_awake: state.service.is_keeping_awake(),
    })
}

async fn get_state(State(state): State<AppState>) -> Response {
    snapshot(&state).map_or_else(internal, |snapshot| axum::Json(snapshot).into_response())
}

async fn get_health() -> axum::Json<DaemonHealth> {
    axum::Json(DaemonHealth {
        name: DAEMON_NAME.to_owned(),
        version: DAEMON_VERSION.to_owned(),
    })
}

async fn check_tools(State(state): State<AppState>) -> axum::Json<Vec<ToolView>> {
    axum::Json(state.tools.check().await)
}

async fn list_jira(State(state): State<AppState>) -> Response {
    let views = state.service.jira_views();
    views.map_or_else(internal, |views| axum::Json(views).into_response())
}

async fn connect_jira(State(state): State<AppState>, body: Bytes) -> Response {
    let input: JiraInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.connect_jira(input).await)
}

async fn disconnect_jira(State(state): State<AppState>, Path(site): Path<String>) -> Response {
    done(state.service.disconnect_jira(&site))
}

async fn list_forges(State(state): State<AppState>) -> Response {
    let views = state.service.forge_views();
    views.map_or_else(internal, |views| axum::Json(views).into_response())
}

async fn connect_forge(State(state): State<AppState>, body: Bytes) -> Response {
    let input: ForgeAccountInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.connect_forge(input).await)
}

async fn disconnect_forge(State(state): State<AppState>, Path(host): Path<String>) -> Response {
    done(state.service.disconnect_forge(&host))
}

/// The periods the usage report covers, in days; without one it covers all time.
const USAGE_PERIOD_DAYS: [u32; 3] = [7, 30, 90];

#[derive(Deserialize)]
struct UsageQuery {
    days: Option<u32>,
}

async fn get_usage(State(state): State<AppState>, Query(query): Query<UsageQuery>) -> Response {
    if query.days.is_some_and(|days| !USAGE_PERIOD_DAYS.contains(&days)) {
        let refusal = tr!(
            "période refusée : 7, 30 ou 90 jours, ou aucune pour tout",
            "period refused: 7, 30 or 90 days, or none for all time"
        );
        return error_response(StatusCode::BAD_REQUEST, &refusal);
    }
    let since = query
        .days
        .map(|days| usage::period_start(days, state.store.now(), &Local));
    usage_report(&state.store, since).map_or_else(internal, |report| axum::Json(report).into_response())
}

fn usage_report(store: &Store, since: Option<String>) -> Result<UsageReport> {
    let steps = store.usage_steps(since.as_deref())?;
    let runs = store.usage_orchestrator_runs(since.as_deref())?;
    Ok(usage::build_report(since, &steps, &runs, &Local))
}

async fn list_projects(State(state): State<AppState>) -> Response {
    state
        .service
        .projects()
        .views()
        .await
        .map_or_else(internal, |projects| axum::Json(projects).into_response())
}

/// The repositories the user may want to declare.
async fn found_projects(State(state): State<AppState>) -> Response {
    state
        .service
        .found_projects()
        .map_or_else(internal, |projects| axum::Json(projects).into_response())
}

async fn add_project(State(state): State<AppState>, body: Bytes) -> Response {
    let input: ProjectFolderInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.projects().add_folder(&input.path).await.map(|_| ()))
}

async fn untick_project(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    done(state.service.projects().untick(&name))
}

async fn list_global_notes(State(state): State<AppState>) -> Response {
    state
        .service
        .projects()
        .list_global_notes()
        .map_or_else(internal, |notes| axum::Json(notes).into_response())
}

async fn stop_daemon(State(state): State<AppState>) -> Response {
    state.stop.notify_one();
    StatusCode::ACCEPTED.into_response()
}

#[derive(Deserialize)]
struct NoteBody {
    note: String,
}

fn validated_note(body: NoteBody) -> std::result::Result<NoteBody, Vec<Issue>> {
    parse_repo_note(&body.note)
        .map(|note| NoteBody { note })
        .map_err(|reason| vec![Issue::new("note", reason)])
}

async fn add_repo_note(State(state): State<AppState>, Path(name): Path<String>, body: Bytes) -> Response {
    let input = match parse_body(&body, validated_note) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.projects().add_note(&name, &input.note) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

async fn add_global_note(State(state): State<AppState>, body: Bytes) -> Response {
    let input = match parse_body(&body, validated_note) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.projects().add_global_note(&input.note) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => internal(error),
    }
}

/// The user adds a brick of his own to the catalogue; every client is told with a new snapshot.
async fn create_brick(State(state): State<AppState>, body: Bytes) -> Response {
    let input: BrickInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.create_brick(&input))
}

/// The user puts a brick out of service or back in; every client is told with a new snapshot.
async fn set_brick_enabled(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: BrickEnabledInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.set_brick_enabled(&id, input.is_enabled) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

/// The user picks the prompt cache TTL of a brick; every client is told with a new snapshot.
async fn set_brick_cache_ttl(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: BrickCacheTtlInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.set_brick_cache_ttl(&id, input.cache_ttl) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

/// The user picks the language of the factory; every client is told with a new snapshot.
async fn set_language(State(state): State<AppState>, body: Bytes) -> Response {
    let input: LanguageInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.set_language(input.language) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

/// 204 when an action of the user is done, 422 with the reason when Atlas refuses it.
fn done(outcome: Result<()>) -> Response {
    match outcome {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

pub fn build_router(deps: ServerDeps) -> Router {
    let state = Arc::new(deps);
    let protected = Router::new()
        .route(routes::STATE, get(get_state))
        .route(routes::TOOLS, get(check_tools))
        .route(routes::JIRA, get(list_jira).post(connect_jira))
        .route(routes::JIRA_SITE, axum::routing::delete(disconnect_jira))
        .route(routes::FORGES, get(list_forges).post(connect_forge))
        .route(routes::FORGE, axum::routing::delete(disconnect_forge))
        .route(routes::USAGE, get(get_usage))
        .route(routes::ARCHIVED_WORKFLOWS, get(get_archived_workflows))
        .route(routes::DAEMON_STOP, post(stop_daemon))
        .route(routes::AGENTS, post(create_agent))
        .route(routes::AGENT_SESSIONS, get(list_sessions))
        .route(routes::AGENT_RESUME, post(resume_agent))
        .route(routes::AGENT_CLOSE, post(close_agent))
        .route(routes::AGENT_SKIP_STEP, post(skip_step))
        .route(routes::AGENT_ARCHIVE, post(archive_agent))
        .route(routes::AGENT_RESTORE, post(restore_agent))
        .route(routes::AGENT_PLAN_DECISION, post(decide_plan))
        .route(routes::REPOS, get(list_projects).post(add_project))
        .route(routes::REPO, axum::routing::delete(untick_project))
        .route(routes::FOUND_REPOS, get(found_projects))
        .route(routes::REPO_NOTES, post(add_repo_note))
        .route(routes::NOTES, get(list_global_notes).post(add_global_note))
        .route(routes::MESSAGE_CATALOGUE_CHANGE, post(decide_catalogue_change))
        .route(routes::ORCHESTRATOR_RESET, post(reset_orchestrator))
        .route(routes::ORCHESTRATOR_RUN_STOP, post(stop_orchestrator_run))
        .route(routes::MESSAGE_WITHDRAW, post(withdraw_message))
        .route(routes::LANGUAGE, post(set_language))
        .route(routes::BRICKS, post(create_brick))
        .route(routes::BRICK_ENABLED, post(set_brick_enabled))
        .route(routes::BRICK_CACHE_TTL, post(set_brick_cache_ttl))
        .route(routes::MESSAGES, post(post_message))
        .route(routes::MESSAGE_UNDO, post(undo_message))
        .route(routes::MAIN_THREAD, get(get_main_thread))
        .route(routes::CHANNELS, post(open_channel))
        .route(routes::ARCHIVED_CHANNELS, get(get_archived_channels))
        .route(routes::CHANNEL, axum::routing::delete(delete_channel))
        .route(routes::CHANNEL_THREAD, get(get_channel_thread))
        .route(routes::CHANNEL_TITLE, post(rename_channel))
        .route(routes::CHANNEL_ARCHIVE, post(archive_channel))
        .route(routes::CHANNEL_REOPEN, post(reopen_channel))
        .route(routes::CHANNEL_DELETION, get(get_channel_deletion))
        .route(routes::CARD_ANSWER, post(answer_card))
        .route(routes::DECISION_CORRECT, post(correct_decision))
        .route(routes::LAUNCH_START, post(start_launch))
        .route(routes::LAUNCH_CANCEL, post(cancel_launch))
        .route(routes::TASKS, post(write_task))
        .route(routes::TASK_COMMENTS, post(comment_task))
        .route(routes::TASK_STATE, post(decide_task))
        .route(routes::DELIVERIES, get(get_delivery))
        .route(routes::DELIVERY_APPROVE, post(approve_delivery))
        .route(routes::DELIVERY_DISCUSSION, post(discuss_delivery))
        .route(routes::DELIVERY_OPTIONS, post(set_merge_options))
        .route(routes::DELIVERY_FILE, get(get_delivery_file))
        .route(routes::DELIVERY_PICTURES, get(get_delivery_pictures))
        .route(routes::DELIVERY_PIPELINE, get(get_delivery_jobs))
        .route(routes::DELIVERY_RESOLVE, post(resolve_conflicts))
        .route(routes::DELIVERY_FEEDBACK, post(address_delivery))
        .route(routes::DELIVERY_FIX, post(fix_findings))
        .route(routes::DELIVERY_REVIEW, post(review_delivery))
        .route(routes::DELIVERY_VERDICT, post(give_verdict))
        .route(routes::DELIVERY_TRIAGE, get(get_triage).post(set_triage))
        .route(routes::DELIVERY_THREADS, get(get_review_threads).post(answer_thread))
        .route(routes::DELIVERY_AWAITING, post(await_colleague))
        .route(routes::DELIVERIES_REFRESH, post(refresh_deliveries))
        .route(routes::DELIVERY_ENVIRONMENT, post(open_environment))
        .route(routes::DELIVERY_ENVIRONMENT_STOP, post(close_environment))
        .route(routes::DELIVERIES_MERGE, post(merge_deliveries))
        .route(routes::HABITS, post(write_habit))
        .route(routes::HABIT, post(change_habit).delete(remove_habit))
        .route(routes::SETTINGS, post(set_setting))
        .route(routes::ONBOARDING, post(set_onboarding))
        .route(PERMISSION_ROUTE, post(hold_action))
        .route(&format!("{HOOKS}{{event}}"), post(run_hook))
        .route(&format!("{SCRIPTS}{{run_id}}"), post(answer_script))
        .route(
            &format!("{AGENT_MCP}{{agent_id}}"),
            post(agent_mcp)
                .get(mcp_method_not_allowed)
                .delete(mcp_method_not_allowed),
        )
        .route(
            ORCHESTRATOR_MCP,
            post(orchestrator_mcp)
                .get(mcp_method_not_allowed)
                .delete(mcp_method_not_allowed),
        )
        .route(
            MAIN_THREAD_MCP,
            post(main_thread_mcp)
                .get(mcp_method_not_allowed)
                .delete(mcp_method_not_allowed),
        )
        .route(
            &format!("{CHANNEL_MCP}{{id}}"),
            post(channel_mcp)
                .get(mcp_method_not_allowed)
                .delete(mcp_method_not_allowed),
        )
        .route(routes::EVENTS, get(open_factory_socket))
        .route(routes::TERMINAL, get(open_terminal_socket))
        .route_layer(axum::middleware::from_fn_with_state(Arc::clone(&state), token_only));
    Router::new()
        .route(routes::HEALTH, get(get_health))
        .merge(protected)
        .layer(axum::middleware::from_fn(local_only))
        .with_state(state)
}

#[cfg(test)]
pub(crate) mod tests;
