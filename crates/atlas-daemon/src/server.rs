// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The HTTP API and the WebSockets of the daemon, on the loopback interface only.
//!
//! The daemon serves no page: the desktop client holds the token every route but the health check
//! asks for.

use crate::language::tr;
use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_REQUEST_METHOD, AUTHORIZATION, HOST, ORIGIN, VARY,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Local;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;

use crate::claude::{HOOK_EVENTS, STATUS_LINE};
use crate::contract::{
    ApproveDeliveryInput, BrickCacheTtlInput, BrickEnabledInput, BrickSummary, CardAnswerInput, CardState,
    CatalogueDecisionInput, ChangeHabitInput, ChannelTitleInput, CreateAgentInput, CreateChannelInput,
    CreateHabitInput, CreateTaskInput, DAEMON_NAME, DAEMON_VERSION, DaemonHealth, DeliveryChangeInput, DeliveryRef,
    Issue, JiraInput, LanguageInput, MergeDeliveriesInput, MessageKind, MessageRole, OnboardingInput,
    PlanDecisionInput, PostMessageInput, ProjectFolderInput, ProjectSummary, ServerEvent, SettingInput, Snapshot,
    TaskCommentInput, TaskDecision, TerminalClientEvent, TerminalServerEvent, ToolView, UsageReport, parse_repo_note,
};
use crate::error::{Error, Result};
use crate::mcp::{Hands, McpServer};
use crate::orchestrator::{MAIN_THREAD, Orchestrator, RunActions, ThreadId};
use crate::sensitive::classify;
use crate::service::{AgentService, Event, Permission, Requester, TerminalEvent, ThreadMessage};
use crate::store::{MessageExtras, Store, to_agent_view, to_archived_workflow_view};
use crate::tools::ToolsProbe;
use crate::usage;

pub struct ServerDeps {
    pub store: Store,
    pub service: AgentService,
    pub orchestrator: Orchestrator,
    /// Secret of the master, held by the desktop shell and the orchestrator; keeps other local
    /// programs and any browser out. The agents get one derived from it (`agent_token`).
    pub token: String,
    /// Told when a client that owns the token asks the daemon to stop, such as the desktop shell.
    pub stop: Arc<Notify>,
    /// The tools of the machine the settings show, checked each time they are asked.
    pub tools: Arc<dyn ToolsProbe>,
}

type AppState = Arc<ServerDeps>;

const LOCAL_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];
/// Hosts of the pages allowed to call the daemon: the desktop shell (`tauri://localhost`, or
/// `http://tauri.localhost` on Windows) and the Vite server it loads in development.
const PAGE_HOSTS: [&str; 4] = ["127.0.0.1", "localhost", "[::1]", "tauri.localhost"];
const SOCKET_PREFIX: &str = "/ws";
const TOKEN_PARAMETER: &str = "token";
const ALLOWED_HEADERS: HeaderValue = HeaderValue::from_static("authorization, content-type");
const ALLOWED_METHODS: HeaderValue = HeaderValue::from_static("GET, POST, DELETE");
const AGENT_HEADER: &str = "x-atlas-agent";
const SESSION_HEADER: &str = "x-atlas-session";
/// The thread of the orchestrator that calls: `main`, or the id of a channel.
const THREAD_HEADER: &str = "x-atlas-thread";
const PERMISSION_ROUTE: &str = "/hooks/pre-tool-use";
/// Resets the terminal of the page before its screen is drawn again from scratch.
const TERMINAL_RESET: &str = "\u{1b}c";

fn hostname(authority: &str) -> &str {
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

/// Compares two secrets in a time that does not tell how much of a guess was right.
fn is_same_secret(given: &str, expected: &str) -> bool {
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
    let agent_id = if let Some(agent_id) = path.strip_prefix("/mcp/agent/") {
        Some(agent_id)
    } else if path.starts_with("/hooks/") {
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
    let is_allowed = path == "/mcp/orchestrator"
        || path.starts_with("/mcp/orchestrator/")
        || (path == PERMISSION_ROUTE
            && request.headers().contains_key(THREAD_HEADER)
            && !request.headers().contains_key(AGENT_HEADER));
    is_allowed && bearer(request).is_some_and(|given| is_same_secret(given, &orchestrator_token(token)))
}

fn holds_token(request: &Request, token: &str) -> bool {
    if bearer(request).is_some_and(|given| is_same_secret(given, token)) {
        return true;
    }
    // A page cannot set a header on a WebSocket: the shell gives the token in the address instead.
    let uri = request.uri();
    uri.path().starts_with(SOCKET_PREFIX)
        && uri.query().is_some_and(|query| {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .any(|(name, value)| name == TOKEN_PARAMETER && is_same_secret(value, token))
        })
}

fn error_response(status: StatusCode, error: impl serde::Serialize) -> Response {
    (status, axum::Json(json!({ "error": error }))).into_response()
}

fn missing_token() -> Response {
    error_response(StatusCode::UNAUTHORIZED, &tr!("jeton manquant", "missing token"))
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

/// Refuses what does not come from this machine: a request that does not target localhost (DNS
/// rebinding), and one sent by a page of another website, which a browser lets through to
/// 127.0.0.1 without asking (a form or a `fetch` with a plain body). The page of the shell is of
/// another origin than the daemon, so its requests are answered with the headers a webview asks for.
async fn local_only(request: Request, next: Next) -> Response {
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
async fn token_only(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let is_allowed = holds_token(&request, &state.token)
        || holds_agent_token(&request, &state.token)
        || holds_orchestrator_token(&request, &state.token);
    if !is_allowed {
        return missing_token();
    }
    next.run(request).await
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
        name: DAEMON_NAME,
        version: DAEMON_VERSION,
    })
}

async fn check_tools(State(state): State<AppState>) -> axum::Json<Vec<ToolView>> {
    axum::Json(state.tools.check().await)
}

async fn get_jira(State(state): State<AppState>) -> Response {
    let view = state.service.jira_view();
    view.map_or_else(internal, |view| axum::Json(view).into_response())
}

async fn connect_jira(State(state): State<AppState>, body: Bytes) -> Response {
    let input: JiraInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.connect_jira(input).await)
}

async fn disconnect_jira(State(state): State<AppState>) -> Response {
    done(state.service.disconnect_jira())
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

/// The repositories the master may want to declare.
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

async fn list_sessions(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    match state.store.get_agent(&agent_id) {
        Ok(None) => unknown_agent(),
        Ok(Some(_)) => state
            .store
            .list_sessions(&agent_id)
            .map_or_else(internal, |sessions| axum::Json(sessions).into_response()),
        Err(error) => internal(error),
    }
}

async fn create_agent(State(state): State<AppState>, body: Bytes) -> Response {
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

async fn resume_agent(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    agent_action(&state, &agent_id, |service| service.resume(&agent_id, None).map(drop))
}

async fn close_agent(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    agent_action(&state, &agent_id, |service| service.close(&agent_id))
}

async fn archive_agent(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    agent_action(&state, &agent_id, |service| service.archive(&agent_id))
}

/// The master closes a step that addresses MR feedback without waiting for the agent.
async fn skip_step(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    match state.store.get_agent(&agent_id) {
        Ok(None) => unknown_agent(),
        Ok(Some(_)) => match state.service.skip_step(&agent_id).await {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => failure(error, StatusCode::CONFLICT),
        },
        Err(error) => internal(error),
    }
}

async fn restore_agent(State(state): State<AppState>, Path(agent_id): Path<String>) -> Response {
    agent_action(&state, &agent_id, |service| service.restore(&agent_id))
}

async fn get_archived_workflows(State(state): State<AppState>) -> Response {
    state.store.list_archived_agents().map_or_else(internal, |agents| {
        let views: Vec<_> = agents.iter().filter_map(to_archived_workflow_view).collect();
        axum::Json(views).into_response()
    })
}

/// The master approves the plan an agent submitted, or asks it for changes.
async fn decide_plan(State(state): State<AppState>, Path(agent_id): Path<String>, body: Bytes) -> Response {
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

/// The master applies or refuses the change to the catalogue a message of the orchestrator proposes.
async fn decide_catalogue_change(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: CatalogueDecisionInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.decide_catalogue_change(&id, input.decision) {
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

/// The master puts a brick out of service or back in; every client is told with a new snapshot.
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

/// The master picks the prompt cache TTL of a brick; every client is told with a new snapshot.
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

/// The master picks the language of the factory; every client is told with a new snapshot.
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

async fn reset_orchestrator(State(state): State<AppState>) -> Response {
    match state.orchestrator.reset() {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::CONFLICT),
    }
}

/// The master gives up the request under way.
async fn stop_orchestrator_run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.orchestrator.stop_run(&id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::CONFLICT),
    }
}

/// The master takes back a message that waits its turn.
async fn withdraw_message(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.orchestrator.withdraw(&id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::CONFLICT),
    }
}

#[derive(Deserialize)]
struct ThreadQuery {
    /// The oldest message the client holds, to read the page before it.
    before: Option<String>,
}

fn thread_page(state: &ServerDeps, thread: ThreadId, query: &ThreadQuery) -> Response {
    match state.orchestrator.thread(&thread, query.before.as_deref()) {
        Ok(page) => axum::Json(page).into_response(),
        Err(error) => failure(error, StatusCode::NOT_FOUND),
    }
}

async fn get_main_thread(State(state): State<AppState>, Query(query): Query<ThreadQuery>) -> Response {
    thread_page(&state, None, &query)
}

async fn get_channel_thread(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ThreadQuery>,
) -> Response {
    thread_page(&state, Some(id), &query)
}

async fn get_archived_channels(State(state): State<AppState>) -> Response {
    state
        .service
        .channel_views(true)
        .map_or_else(internal, |channels| axum::Json(channels).into_response())
}

/// 204 when an action of the master is done, 422 with the reason when Atlas refuses it.
fn done(outcome: Result<()>) -> Response {
    match outcome {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

async fn write_task(State(state): State<AppState>, body: Bytes) -> Response {
    let input: CreateTaskInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.write_task(&input.text) {
        Ok(task) => (StatusCode::CREATED, axum::Json(task)).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

async fn comment_task(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: TaskCommentInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.comment_task(&id, &input.text))
}

async fn decide_task(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let decision: TaskDecision = match parse_body(&body, Ok) {
        Ok(decision) => decision,
        Err(response) => return *response,
    };
    pass_on(&state, state.service.decide_task(&id, &decision))
}

async fn get_delivery(State(state): State<AppState>, Query(delivery): Query<DeliveryRef>) -> Response {
    match state.service.delivery_detail(&delivery).await {
        Ok(detail) => axum::Json(detail).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

async fn approve_delivery(State(state): State<AppState>, body: Bytes) -> Response {
    let input: ApproveDeliveryInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.approve_delivery(&input.delivery, input.is_approved))
}

async fn change_delivery(State(state): State<AppState>, body: Bytes) -> Response {
    let input: DeliveryChangeInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.change_delivery(&input.delivery, &input.text))
}

async fn review_delivery(State(state): State<AppState>, body: Bytes) -> Response {
    let delivery: DeliveryRef = match parse_body(&body, Ok) {
        Ok(delivery) => delivery,
        Err(response) => return *response,
    };
    done(state.service.review_delivery(&delivery))
}

async fn merge_deliveries(State(state): State<AppState>, body: Bytes) -> Response {
    let input: MergeDeliveriesInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    // Apart from the request: a client that hangs up must not leave a merge halfway.
    let service = state.service.clone();
    match tokio::spawn(async move { service.merge_deliveries(&input.deliveries).await }).await {
        Ok(outcome) => done(outcome),
        Err(error) => internal(Error::internal(error.to_string())),
    }
}

async fn write_habit(State(state): State<AppState>, body: Bytes) -> Response {
    let input: CreateHabitInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.write_habit(&input.text) {
        Ok(habit) => (StatusCode::CREATED, axum::Json(habit)).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

async fn change_habit(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: ChangeHabitInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.change_habit(&id, input.text.as_deref(), input.is_on))
}

async fn remove_habit(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.remove_habit(&id))
}

async fn open_channel(State(state): State<AppState>, body: Bytes) -> Response {
    let input: CreateChannelInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match state.service.open_channel(&input) {
        Ok(channel) => (StatusCode::CREATED, axum::Json(channel)).into_response(),
        Err(error) => failure(error, StatusCode::UNPROCESSABLE_ENTITY),
    }
}

async fn rename_channel(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: ChannelTitleInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.rename_channel(&id, &input.title))
}

async fn archive_channel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.archive_channel_aloud(&id, None))
}

async fn reopen_channel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.reopen_channel(&id))
}

/// What deleting the channel would lose, which the client shows before it asks.
async fn get_channel_deletion(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.service.channel_deletion(&id) {
        Ok(deletion) => axum::Json(deletion).into_response(),
        Err(error) => failure(error, StatusCode::NOT_FOUND),
    }
}

async fn delete_channel(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.delete_channel(&id))
}

/// Hands on words of the master meant for the session of a thread, when there are any.
fn pass_on(state: &ServerDeps, outcome: Result<Option<ThreadMessage>>) -> Response {
    done(outcome.and_then(|message| match message {
        Some(message) => state.orchestrator.say(message).map(drop),
        None => Ok(()),
    }))
}

async fn answer_card(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: CardAnswerInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    // Apart from the request: a client that hangs up must not leave a launch halfway.
    let service = state.service.clone();
    let answered = tokio::spawn(async move { service.answer_card(&id, input).await }).await;
    pass_on(
        &state,
        answered.unwrap_or_else(|error| Err(Error::internal(error.to_string()))),
    )
}

#[derive(Deserialize)]
struct CorrectionInput {
    text: String,
}

async fn correct_decision(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
    let input: CorrectionInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    pass_on(&state, state.service.correct_decision(&id, &input.text))
}

/// The master takes back what a message tells: a hand-over, an archiving, a setting.
async fn undo_message(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.orchestrator.undo(&id))
}

async fn start_launch(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let service = state.service.clone();
    let started = tokio::spawn(async move { service.start_launch(&id).await }).await;
    done(started.unwrap_or_else(|error| Err(Error::internal(error.to_string()))))
}

async fn cancel_launch(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    done(state.service.cancel_launch(&id))
}

async fn set_setting(State(state): State<AppState>, body: Bytes) -> Response {
    let input: SettingInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.set_setting(&input).map(drop))
}

async fn set_onboarding(State(state): State<AppState>, body: Bytes) -> Response {
    let input: OnboardingInput = match parse_body(&body, Ok) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    done(state.service.set_onboarding_step(input.step))
}

/// Posts a message in a thread and tells the clients.
fn say(state: &ServerDeps, thread: &ThreadId, role: MessageRole, kind: MessageKind, text: &str) -> Result<()> {
    let extras = MessageExtras {
        kind: Some(kind),
        channel_id: thread.clone(),
        ..MessageExtras::default()
    };
    state.service.post_message_as(role, text, None, extras).map(drop)
}

fn post_message_to_factory(state: &ServerDeps, input: PostMessageInput) -> Result<()> {
    let thread = input.channel_id;
    if let Some(id) = &thread {
        state.service.reopen_channel(id)?;
    }
    say(state, &thread, MessageRole::User, MessageKind::Text, &input.text)?;
    if input.broadcast && state.service.active_agent_count()? > 0 {
        let count = state.service.broadcast(&input.text)?;
        return say(
            state,
            &thread,
            MessageRole::Assistant,
            MessageKind::Broadcast,
            &tr!(
                "Message diffusé à {count} agent{}.",
                "Message broadcast to {count} agent{}.",
                if count > 1 { "s" } else { "" }
            ),
        );
    }
    // A broadcast nobody would receive is most often an answer to the orchestrator sent with the toggle left on.
    if input.broadcast {
        say(
            state,
            &thread,
            MessageRole::Assistant,
            MessageKind::Broadcast,
            &tr!(
                "Aucun agent actif à qui diffuser : le message part à l'orchestrateur.",
                "No active agent to broadcast to: the message goes to the orchestrator."
            ),
        )?;
    }
    tokio::spawn(
        state
            .orchestrator
            .chat(thread, input.text, input.mentions, input.projects),
    );
    Ok(())
}

async fn post_message(State(state): State<AppState>, body: Bytes) -> Response {
    let input = match parse_body(&body, PostMessageInput::validated) {
        Ok(input) => input,
        Err(response) => return *response,
    };
    match post_message_to_factory(&state, input) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(error) => failure(error, StatusCode::NOT_FOUND),
    }
}

/// Holds a sensitive action of a session until the master decides. The hook classified it already,
/// and only what is worked out here is trusted.
async fn hold_action(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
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
pub fn hook_output(service: &AgentService, event: &str, agent_id: &str, payload: &Value) -> Result<Option<Value>> {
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

async fn run_hook(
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
struct AgentMcpQuery {
    session: Option<String>,
}

async fn agent_mcp(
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
    serve_mcp(McpServer::Orchestrator(hands), body).await
}

async fn orchestrator_mcp(State(state): State<AppState>, body: Bytes) -> Response {
    serve_orchestrator_mcp(&state, None, None, &body).await
}

async fn main_thread_mcp(State(state): State<AppState>, body: Bytes) -> Response {
    queued_orchestrator_mcp(state, None, body).await
}

async fn channel_mcp(State(state): State<AppState>, Path(id): Path<String>, body: Bytes) -> Response {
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
async fn mcp_method_not_allowed() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

async fn send_json(socket: &mut WebSocket, event: &impl serde::Serialize) -> bool {
    match serde_json::to_string(event) {
        Ok(text) => socket.send(Message::Text(text.into())).await.is_ok(),
        Err(_) => false,
    }
}

/// What a client is sent for an event; none for one it does not hear of as such.
fn to_server_event(event: Event, service: &AgentService) -> Result<Option<ServerEvent>> {
    Ok(Some(match event {
        // Told with a whole snapshot, which carries the language, the catalogue and the projects.
        Event::Language | Event::Catalogue | Event::Projects => return Ok(None),
        // An archived agent left the board: its last update must not bring it back.
        Event::Agent(agent) if agent.archived_at.is_some() => return Ok(None),
        Event::Agent(agent) => ServerEvent::Agent {
            agent: Box::new(to_agent_view(&agent, &service.catalogue())),
        },
        Event::Archived(agent_id) => ServerEvent::Archived { agent_id },
        Event::Message(message) => ServerEvent::Message { message },
        Event::Activity(activity) => ServerEvent::Activity { activity },
        Event::Channel(channel) => ServerEvent::Channel {
            channel,
            archived_count: service.archived_channel_count()?,
        },
        Event::ChannelRemoved(channel_id) => ServerEvent::ChannelRemoved {
            channel_id,
            archived_count: service.archived_channel_count()?,
        },
        Event::Card(card) => ServerEvent::Card { card },
        Event::Notes {
            channel_id,
            decisions,
            launches,
        } => ServerEvent::Notes {
            channel_id,
            decisions,
            launches,
        },
        Event::Task(task) => ServerEvent::Task { task },
        Event::Habits => ServerEvent::Habits {
            habits: service.habit_views()?,
        },
        Event::Quota => ServerEvent::Quota {
            quota: service.quota_view()?,
        },
        Event::Deliveries => ServerEvent::Deliveries {
            deliveries: service.delivery_views()?,
            approval_record: service.approval_record()?,
        },
        Event::Settings => ServerEvent::Settings {
            settings: service.setting_views()?,
        },
        Event::Onboarding(step) => ServerEvent::Onboarding { step },
        Event::Withdrawn(message_ids) => ServerEvent::MessagesRemoved { message_ids },
        Event::KeepingAwake(is_keeping_awake) => ServerEvent::KeepingAwake { is_keeping_awake },
        Event::Reset => ServerEvent::Reset,
    }))
}

async fn send_snapshot(socket: &mut WebSocket, state: &ServerDeps) -> bool {
    match snapshot(state) {
        Ok(snapshot) => {
            send_json(
                socket,
                &ServerEvent::Snapshot {
                    snapshot: Box::new(snapshot),
                },
            )
            .await
        }
        Err(error) => {
            tracing::error!(
                "{}",
                tr!(
                    "état de l'usine illisible : {error}",
                    "state of the factory unreadable: {error}"
                )
            );
            false
        }
    }
}

async fn factory_socket(mut socket: WebSocket, state: AppState) {
    let mut events = state.service.subscribe();
    if !send_snapshot(&mut socket, &state).await {
        return;
    }
    loop {
        tokio::select! {
            event = events.recv() => {
                let is_sent = match event {
                    Ok(Event::Language | Event::Catalogue | Event::Projects) => send_snapshot(&mut socket, &state).await,
                    Ok(event) => match to_server_event(event, &state.service) {
                        Ok(Some(event)) => send_json(&mut socket, &event).await,
                        Ok(None) => true,
                        Err(error) => {
                            tracing::error!("{error}");
                            true
                        }
                    },
                    // Too slow to follow: the whole state replaces what was missed.
                    Err(RecvError::Lagged(_)) => send_snapshot(&mut socket, &state).await,
                    Err(RecvError::Closed) => false,
                };
                if !is_sent {
                    return;
                }
            }
            received = socket.recv() => {
                if !matches!(received, Some(Ok(_))) {
                    return;
                }
            }
        }
    }
}

async fn open_factory_socket(State(state): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| factory_socket(socket, state))
}

async fn terminal_socket(mut socket: WebSocket, state: AppState, agent_id: String) {
    let service = &state.service;
    if !service.has_live_session(&agent_id) {
        send_json(&mut socket, &TerminalServerEvent::Exit { code: None }).await;
        return;
    }
    // The client gives its size first: the session's terminal takes it, then the screen is sent as it
    // stands at that size, followed by what the session prints from then on.
    let mut output: Option<tokio::sync::broadcast::Receiver<TerminalEvent>> = None;
    let mut exits = service.subscribe_terminal();
    loop {
        tokio::select! {
            received = socket.recv() => {
                let Some(Ok(message)) = received else {
                    return;
                };
                let Message::Text(text) = message else {
                    continue;
                };
                match serde_json::from_str::<TerminalClientEvent>(text.as_str()) {
                    Ok(TerminalClientEvent::Input { data }) => service.write_to_terminal(&agent_id, &data),
                    Ok(TerminalClientEvent::Resize { cols, rows }) if cols > 0 && rows > 0 => {
                        service.resize_terminal(&agent_id, cols, rows);
                        if output.is_none() && let Some((screen, receiver)) = service.attach_terminal(&agent_id) {
                            if !screen.is_empty() && !send_json(&mut socket, &TerminalServerEvent::Output { data: screen }).await {
                                return;
                            }
                            output = Some(receiver);
                        }
                    }
                    _ => {}
                }
            }
            event = async {
                match output.as_mut() {
                    Some(output) => output.recv().await,
                    None => exits.recv().await,
                }
            } => {
                let is_attached = output.is_some();
                let to_send = match event {
                    Ok(TerminalEvent::Output { agent_id: source, data }) if source == agent_id && is_attached => {
                        Some(TerminalServerEvent::Output { data })
                    }
                    Ok(TerminalEvent::Exit { agent_id: source, code }) if source == agent_id => Some(TerminalServerEvent::Exit { code }),
                    Ok(_) => None,
                    // Too slow to follow, and the exit may be among what was missed.
                    Err(RecvError::Lagged(_)) if !service.has_live_session(&agent_id) => {
                        Some(TerminalServerEvent::Exit { code: None })
                    }
                    // Too slow to follow: the screen is drawn again as it stands.
                    Err(RecvError::Lagged(_)) => match service.attach_terminal(&agent_id).filter(|_| is_attached) {
                        Some((screen, receiver)) => {
                            output = Some(receiver);
                            Some(TerminalServerEvent::Output { data: format!("{TERMINAL_RESET}{screen}") })
                        }
                        None => None,
                    },
                    Err(RecvError::Closed) => return,
                };
                if let Some(event) = to_send && !send_json(&mut socket, &event).await {
                    return;
                }
            }
        }
    }
}

async fn open_terminal_socket(
    State(state): State<AppState>,
    Path(agent_id): Path<String>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.on_upgrade(move |socket| terminal_socket(socket, state, agent_id))
}

pub fn build_router(deps: ServerDeps) -> Router {
    let state = Arc::new(deps);
    let protected = Router::new()
        .route("/api/state", get(get_state))
        .route("/api/tools", get(check_tools))
        .route("/api/jira", get(get_jira).post(connect_jira).delete(disconnect_jira))
        .route("/api/usage", get(get_usage))
        .route("/api/archived-workflows", get(get_archived_workflows))
        .route("/api/daemon/stop", post(stop_daemon))
        .route("/api/agents", post(create_agent))
        .route("/api/agents/{id}/sessions", get(list_sessions))
        .route("/api/agents/{id}/resume", post(resume_agent))
        .route("/api/agents/{id}/close", post(close_agent))
        .route("/api/agents/{id}/skip-step", post(skip_step))
        .route("/api/agents/{id}/archive", post(archive_agent))
        .route("/api/agents/{id}/restore", post(restore_agent))
        .route("/api/agents/{id}/plan-decision", post(decide_plan))
        .route("/api/repos", get(list_projects).post(add_project))
        .route("/api/repos/{name}", axum::routing::delete(untick_project))
        .route("/api/found-repos", get(found_projects))
        .route("/api/repos/{name}/notes", post(add_repo_note))
        .route("/api/notes", get(list_global_notes).post(add_global_note))
        .route("/api/messages/{id}/catalogue-change", post(decide_catalogue_change))
        .route("/api/orchestrator/reset", post(reset_orchestrator))
        .route("/api/orchestrator/runs/{id}/stop", post(stop_orchestrator_run))
        .route("/api/messages/{id}/withdraw", post(withdraw_message))
        .route("/api/language", post(set_language))
        .route("/api/bricks/{id}/enabled", post(set_brick_enabled))
        .route("/api/bricks/{id}/cache-ttl", post(set_brick_cache_ttl))
        .route("/api/messages", post(post_message))
        .route("/api/messages/{id}/undo", post(undo_message))
        .route("/api/threads/main", get(get_main_thread))
        .route("/api/channels", post(open_channel))
        .route("/api/archived-channels", get(get_archived_channels))
        .route("/api/channels/{id}", axum::routing::delete(delete_channel))
        .route("/api/channels/{id}/thread", get(get_channel_thread))
        .route("/api/channels/{id}/title", post(rename_channel))
        .route("/api/channels/{id}/archive", post(archive_channel))
        .route("/api/channels/{id}/reopen", post(reopen_channel))
        .route("/api/channels/{id}/deletion", get(get_channel_deletion))
        .route("/api/cards/{id}/answer", post(answer_card))
        .route("/api/decisions/{id}/correct", post(correct_decision))
        .route("/api/launches/{id}/start", post(start_launch))
        .route("/api/launches/{id}/cancel", post(cancel_launch))
        .route("/api/tasks", post(write_task))
        .route("/api/tasks/{id}/comments", post(comment_task))
        .route("/api/tasks/{id}/state", post(decide_task))
        .route("/api/deliveries", get(get_delivery))
        .route("/api/deliveries/approve", post(approve_delivery))
        .route("/api/deliveries/change", post(change_delivery))
        .route("/api/deliveries/review", post(review_delivery))
        .route("/api/deliveries/merge", post(merge_deliveries))
        .route("/api/habits", post(write_habit))
        .route("/api/habits/{id}", post(change_habit).delete(remove_habit))
        .route("/api/settings", post(set_setting))
        .route("/api/onboarding", post(set_onboarding))
        .route(PERMISSION_ROUTE, post(hold_action))
        .route("/hooks/{event}", post(run_hook))
        .route(
            "/mcp/agent/{agent_id}",
            post(agent_mcp)
                .get(mcp_method_not_allowed)
                .delete(mcp_method_not_allowed),
        )
        .route(
            "/mcp/orchestrator",
            post(orchestrator_mcp)
                .get(mcp_method_not_allowed)
                .delete(mcp_method_not_allowed),
        )
        .route(
            "/mcp/orchestrator/queue",
            post(main_thread_mcp)
                .get(mcp_method_not_allowed)
                .delete(mcp_method_not_allowed),
        )
        .route(
            "/mcp/orchestrator/channel/{id}",
            post(channel_mcp)
                .get(mcp_method_not_allowed)
                .delete(mcp_method_not_allowed),
        )
        .route("/ws", get(open_factory_socket))
        .route("/ws/terminal/{agent_id}", get(open_terminal_socket))
        .route_layer(axum::middleware::from_fn_with_state(Arc::clone(&state), token_only));
    Router::new()
        .route("/api/health", get(get_health))
        .merge(protected)
        .layer(axum::middleware::from_fn(local_only))
        .with_state(state)
}

#[cfg(test)]
mod tests;
