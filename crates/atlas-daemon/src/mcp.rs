// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The two MCP servers of the daemon, served over stateless Streamable HTTP with JSON answers:
//! the workflow tools an agent pulls its work from, and the orchestrator's hands on the factory.
//!
//! The tools and their input schemas are the published contract in `assets/*-tools.json`.

use std::sync::{LazyLock, PoisonError};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::contract::{
    CardContent, CardKind, CardOption, CatalogueChange, ChannelView, CreateAgentInput, DAEMON_VERSION, MessageRole,
    PlannedStep, RepoInput, SettingInput, SettingScope, StepState, TaskDecision, TaskState, TaskView, ThreadView,
    inline_issues,
};
use crate::error::{Error, Result, refuse};
use crate::language::tr;
use crate::orchestrator::{Orchestrator, RunActions, ThreadId};
use crate::service::{AgentService, CompleteStepInput, ConditionInput, SUGGESTION_LIMIT};
use crate::store::{AgentRecord, NewCard, Store, to_agent_view};
use atlas_link::Channel;

const SERVER_NAME: &str = "atlas";
/// Protocol revision answered to a client that names none.
const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";
const METHOD_NOT_FOUND: i32 = -32601;
const INVALID_REQUEST: i32 = -32600;
const INTERNAL_ERROR: i32 = -32603;
const DEFAULT_TERMINAL_LINES: usize = 40;
const TERMINAL_LINES: std::ops::RangeInclusive<usize> = 5..=200;

/// Marks a tool that Claude Code loads with the session instead of deferring it behind ToolSearch.
const ALWAYS_LOAD_META: &str = "anthropic/alwaysLoad";

/// The shipped tool definitions, each marked to load with the session: every session of an agent
/// or of the orchestrator needs its Atlas tools, and a deferred one costs a ToolSearch round trip
/// and fails when called before its schema is loaded.
fn parse_tools(source: &str, channel: Channel) -> Value {
    let mut tools: Value = serde_json::from_str(&source.replace("{home}", &channel.home_path()))
        .expect("the tool definitions shipped with the daemon are valid JSON");
    for tool in tools.as_array_mut().into_iter().flatten() {
        tool["_meta"] = json!({ ALWAYS_LOAD_META: true });
    }
    tools
}

const ORCHESTRATOR_TOOLS_SOURCE: &str = include_str!("../assets/orchestrator-tools.json");

static AGENT_TOOLS: LazyLock<Value> =
    LazyLock::new(|| parse_tools(include_str!("../assets/agent-tools.json"), atlas_link::CHANNEL));
static ORCHESTRATOR_TOOLS: LazyLock<Value> =
    LazyLock::new(|| parse_tools(ORCHESTRATOR_TOOLS_SOURCE, atlas_link::CHANNEL));

#[derive(Clone)]
pub enum McpServer {
    /// The workflow tools of one agent, bound to it by the URL, as one of its sessions calls them.
    Agent {
        service: AgentService,
        agent_id: String,
        /// The session that calls, when it says: one Atlas closed is not the agent any more.
        session_id: Option<String>,
    },
    /// Everything the orchestrator may do to the factory.
    Orchestrator(Hands),
}

/// What the tools of a session of the orchestrator act on.
#[derive(Clone)]
pub struct Hands {
    pub service: AgentService,
    pub store: Store,
    pub orchestrator: Orchestrator,
    /// The thread the session holds: a channel, or the main one.
    pub thread: ThreadId,
    /// Where what the tools do is noted, for the queued run the master may stop.
    pub actions: Option<RunActions>,
}

/// The arguments of a tool call, read as the tool expects them; a mismatch is a refusal the model can read.
fn arguments<T: DeserializeOwned>(tool: &str, arguments: Value) -> Result<T> {
    serde_json::from_value(arguments)
        .map_err(|error| Error::refusal(format!("Invalid arguments for tool {tool}: {error}")))
}

fn required(field: &str, value: &str) -> Result<()> {
    if value.is_empty() {
        refuse!("{field} : texte vide", "{field}: empty text");
    }
    Ok(())
}

fn to_json(value: &impl serde::Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

/// The agent an orchestrator tool names, refused in words the orchestrator can act on when it is unknown.
fn require_agent(store: &Store, agent_id: &str) -> Result<AgentRecord> {
    match store.get_agent(agent_id)? {
        Some(agent) => Ok(agent),
        None => refuse!("agent inconnu : {agent_id}", "unknown agent: {agent_id}"),
    }
}

/// One agent on one line: tool results are re-read on every turn of the orchestrator, so they stay small.
pub fn describe_agent_line(agent: &AgentRecord, is_session_open: bool) -> String {
    let path: Vec<String> = agent
        .steps
        .iter()
        .filter(|step| !matches!(step.state, StepState::Skipped | StepState::External))
        .map(|step| {
            if step.state == StepState::Current {
                format!("[{}]", step.brick_id)
            } else {
                step.brick_id.clone()
            }
        })
        .collect();
    let reason = agent
        .status_reason
        .as_deref()
        .filter(|reason| !reason.is_empty())
        .map(|reason| format!(" ({reason})"))
        .unwrap_or_default();
    let channel = agent
        .channel
        .as_ref()
        .map(|channel| format!(" | channel {} (channelId {})", channel.title, channel.id))
        .unwrap_or_default();
    format!(
        "{} | {} | project {}{channel} | {}{reason} | session {} | {} | agentId {}",
        agent.ticket_ref,
        agent.title,
        agent.repo_name,
        agent.status.as_str(),
        if is_session_open { "open" } else { "closed" },
        path.join(" > "),
        agent.id
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkOnBranch {
    branch: String,
    base_branch: Option<String>,
}

#[derive(Deserialize)]
struct RequestRepo {
    repo: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProposeNote {
    note: String,
    repo: Option<String>,
    all_projects: Option<bool>,
}

#[derive(Deserialize)]
struct AskUser {
    question: String,
    context: Option<String>,
    #[serde(default)]
    options: Vec<CardOption>,
    advice: Option<String>,
}

#[derive(Deserialize)]
struct RecordDecision {
    subject: String,
    choice: String,
    reason: Option<String>,
}

#[derive(Deserialize)]
struct Reason {
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReplyToThread {
    thread_id: String,
    body: Option<String>,
}

async fn call_agent_tool(service: &AgentService, agent_id: &str, tool: &str, input: Value) -> Result<String> {
    match tool {
        "next_step" => {
            let is_full = input.get("full").and_then(Value::as_bool).unwrap_or(false);
            service.next_step_when_ready(agent_id, is_full).await
        }
        "complete_step" => {
            service
                .complete_step(agent_id, arguments::<CompleteStepInput>(tool, input)?)
                .await
        }
        "work_on_branch" => {
            let input: WorkOnBranch = arguments(tool, input)?;
            required("branch", &input.branch)?;
            service
                .work_on_branch(agent_id, &input.branch, input.base_branch.as_deref())
                .await
        }
        "request_repo" => {
            let input: RequestRepo = arguments(tool, input)?;
            required("repo", &input.repo)?;
            required("reason", &input.reason)?;
            service.request_repo(agent_id, &input.repo, &input.reason).await
        }
        "propose_task" => service.propose_task(agent_id, arguments(tool, input)?),
        "propose_note" => {
            let input: ProposeNote = arguments(tool, input)?;
            service.propose_note(
                agent_id,
                &input.note,
                input.repo.as_deref(),
                input.all_projects.unwrap_or(false),
            )
        }
        "ask_user" => {
            let input: AskUser = arguments(tool, input)?;
            required("question", &input.question)?;
            service.ask_user(
                agent_id,
                CardContent {
                    title: input.question,
                    body: input.context,
                    options: input.options,
                    advice: input.advice,
                    ..CardContent::default()
                },
            )
        }
        "record_decision" => {
            let input: RecordDecision = arguments(tool, input)?;
            service.record_decision(agent_id, &input.subject, &input.choice, input.reason.as_deref())
        }
        "block" => {
            let input: Reason = arguments(tool, input)?;
            required("reason", &input.reason)?;
            service.block(agent_id, &input.reason)
        }
        "reply_to_thread" => {
            let input: ReplyToThread = arguments(tool, input)?;
            required("threadId", &input.thread_id)?;
            if let Some(body) = &input.body {
                required("body", body)?;
            }
            service
                .reply_to_thread(agent_id, &input.thread_id, input.body.as_deref())
                .await
        }
        _ => Err(Error::refusal(format!("MCP error -32602: Tool {tool} not found"))),
    }
}

#[derive(Deserialize)]
struct RepoNote {
    repo: Option<String>,
    note: String,
}

#[derive(Deserialize)]
struct RepoNotes {
    repo: Option<String>,
    notes: Vec<String>,
}

#[derive(Deserialize)]
struct RepoSetup {
    repo: String,
    command: Option<String>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentOnly {
    agent_id: String,
}

fn approved_by_default() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApproveStep {
    agent_id: String,
    #[serde(default = "approved_by_default")]
    approved: bool,
    reason: String,
    steps: Option<Vec<PlannedStep>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangeWorkflow {
    agent_id: String,
    steps: Vec<PlannedStep>,
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StopAgent {
    agent_id: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResumeAgent {
    agent_id: String,
    prompt: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadTerminal {
    agent_id: String,
    lines: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendToAgent {
    agent_id: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NotifyMaster {
    text: String,
    agent_id: Option<String>,
}

#[derive(Deserialize)]
struct ProposeCatalogueChange {
    change: CatalogueChange,
    reason: String,
}

#[derive(Deserialize)]
struct Broadcast {
    text: String,
}

/// What `launch_agent` takes besides the launch itself.
#[derive(Deserialize)]
struct LaunchTiming {
    #[serde(default)]
    after: Vec<ConditionInput>,
    size: Option<WorkSize>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum WorkSize {
    Small,
    Medium,
    Large,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LaunchOnly {
    launch_id: String,
}

#[derive(Deserialize)]
struct ListChannels {
    #[serde(default)]
    archived: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewChannelInput {
    title: String,
    project: Option<String>,
    ticket_ref: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RouteMessage {
    channel_id: String,
    text: String,
}

/// The channel a tool is about: the one of the session when it names none.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelOnly {
    channel_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DescribeChannel {
    channel_id: Option<String>,
    title: Option<String>,
    summary: Option<String>,
    ticket_ref: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangeSetting {
    key: String,
    value: Option<String>,
    project: Option<String>,
    channel_id: Option<String>,
}

#[derive(Deserialize)]
struct ShowCard {
    kind: CardKind,
    #[serde(flatten)]
    content: CardContent,
}

#[derive(Deserialize)]
struct SuggestReplies {
    replies: Vec<String>,
}

#[derive(Deserialize)]
struct ListTasks {
    #[serde(default)]
    ended: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeTasks {
    task_id: String,
    into: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HabitOnly {
    habit_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DecideTask {
    task_id: String,
    decision: DecisionName,
    at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum DecisionName {
    Start,
    Later,
    Done,
    Drop,
    Reopen,
}

/// One task on one line: what it asks for and when it comes back.
fn describe_task_line(service: &AgentService, task: &TaskView) -> String {
    let mut facts = vec![
        task.title.clone(),
        task.state.as_str().to_owned(),
        format!("priority {}", task.priority.as_str()),
        format!("from {}", task.origins[0].author.as_str()),
    ];
    facts.extend(task.project.iter().map(|project| format!("project {project}")));
    facts.extend(task.origins[0].label.clone());
    if task.state == TaskState::Waiting {
        facts.push(if task.conditions.is_empty() {
            "back at the next regular point".to_owned()
        } else {
            let conditions = task.conditions.iter();
            conditions
                .map(|condition| service.describe_condition(condition))
                .collect::<Vec<_>>()
                .join(", ")
        });
    }
    facts.extend((!task.summary.is_empty()).then(|| task.summary.clone()));
    facts.push(format!("taskId {}", task.id));
    facts.join(" | ")
}

/// One channel on one line, as short as the line of an agent.
fn describe_channel_line(channel: &ChannelView) -> String {
    let optional = |name: &str, value: &Option<String>| {
        value
            .as_ref()
            .map(|value| format!(" | {name} {value}"))
            .unwrap_or_default()
    };
    let state = serde_json::to_value(channel.state).unwrap_or_default();
    format!(
        "{}{}{} | {}{} | {} agent(s), {} card(s) waiting for the master | last activity {}{} | channelId {}",
        channel.title,
        optional("project", &channel.project),
        optional("ticket", &channel.ticket_ref),
        state.as_str().unwrap_or_default(),
        optional("detail", &channel.state_detail),
        channel.agent_count,
        channel.waiting_count,
        channel.active_at,
        optional("summary:", &channel.summary),
        channel.id
    )
}

/// The latest exchanges of a channel, its cards, what was decided and what waits.
fn describe_thread(thread: &ThreadView) -> String {
    let mut lines = Vec::new();
    for message in &thread.messages {
        let author = if message.role == MessageRole::User {
            "Master"
        } else {
            "Atlas"
        };
        let card = message
            .card_id
            .as_ref()
            .and_then(|id| thread.cards.iter().find(|card| &card.id == id));
        let mut line = format!("{author}: {}", message.text);
        if let Some(card) = card {
            line.push_str(&format!(
                "[{} card, {}] {}",
                card.kind.as_str(),
                card.state.as_str(),
                card.content.title
            ));
            if let Some(answer) = &card.answer {
                line.push_str(&format!(" -> answered: {answer}"));
            }
        }
        lines.push(line);
    }
    lines.extend(thread.decisions.iter().map(|decision| {
        let choice = decision.correction.as_ref().unwrap_or(&decision.choice);
        format!("Decided: {}: {choice}", decision.subject)
    }));
    lines.extend(thread.launches.iter().map(|launch| {
        let problem = launch.problem.as_deref().unwrap_or("waits for its conditions");
        format!("Planned launch: {} ({problem}) | launchId {}", launch.title, launch.id)
    }));
    if lines.is_empty() {
        return "Nothing in this channel yet.".to_owned();
    }
    lines.join("\n")
}

/// The channel a tool names, else the one of the session.
fn channel_of(hands: &Hands, named: Option<String>) -> Result<String> {
    match named.filter(|id| !id.is_empty()).or_else(|| hands.thread.clone()) {
        Some(id) => Ok(id),
        None => refuse!(
            "channelId : requis depuis le fil principal",
            "channelId: required from the main thread"
        ),
    }
}

async fn launch_agent(hands: &Hands, mut input: Value) -> Result<String> {
    let tool = "launch_agent";
    // The work of a channel stays in it.
    if let (Some(thread), Some(fields)) = (&hands.thread, input.as_object_mut())
        && fields.get("channelId").is_none_or(Value::is_null)
    {
        fields.insert("channelId".to_owned(), json!(thread));
    }
    let timing: LaunchTiming = arguments(tool, input.clone())?;
    let launch = arguments::<CreateAgentInput>(tool, input.clone())?
        .validated()
        .map_err(|issues| Error::refusal(inline_issues(&issues, true)))?;
    if launch.steps.is_none() {
        refuse!("steps : le parcours est requis", "steps: the workflow is required");
    }
    if launch.reason.is_none() {
        refuse!(
            "reason : la raison du parcours est requise",
            "reason: the reason for the workflow is required"
        );
    }
    if !timing.after.is_empty() {
        return hands.service.plan_launch(&input, timing.after);
    }
    if timing.size == Some(WorkSize::Large)
        && let Some(held) = hands.service.hold_launch(&input)?
    {
        return Ok(held);
    }
    let agent = hands.service.launch(launch).await?;
    Ok(format!("Launched. {}", describe_agent_line(&agent, true)))
}

/// The tools of the channels, the settings and the cards; none for a tool that is not one of them.
fn call_thread_tool(hands: &Hands, tool: &str, input: Value) -> Result<Option<String>> {
    let service = &hands.service;
    let thread = hands.thread.as_deref();
    Ok(Some(match tool {
        "list_channels" => {
            let input: ListChannels = arguments(tool, input)?;
            let channels = service.channel_views(input.archived)?;
            let lines: Vec<String> = channels.iter().map(describe_channel_line).collect();
            if lines.is_empty() {
                "No channel.".to_owned()
            } else {
                lines.join("\n")
            }
        }
        "read_channel" => {
            let input: ChannelOnly = arguments(tool, input)?;
            let id = channel_of(hands, input.channel_id)?;
            describe_thread(&service.thread(Some(&id), None, None)?)
        }
        "create_channel" => {
            let input: NewChannelInput = arguments(tool, input)?;
            let channel = service.create_channel(
                &input.title,
                false,
                input.project.as_deref(),
                input.ticket_ref.as_deref(),
            )?;
            format!("Channel opened. channelId {}", channel.id)
        }
        "route_message" => {
            let input: RouteMessage = arguments(tool, input)?;
            required("text", &input.text)?;
            if thread == Some(input.channel_id.as_str()) {
                refuse!(
                    "ce message est déjà dans ce channel",
                    "this message is already in this channel"
                );
            }
            hands.orchestrator.route(&input.channel_id, &input.text)?
        }
        "describe_channel" => {
            let input: DescribeChannel = arguments(tool, input)?;
            service.describe_channel(
                &channel_of(hands, input.channel_id)?,
                input.title.as_deref(),
                input.summary.as_deref(),
                input.ticket_ref.as_deref(),
            )?
        }
        "archive_channel" => {
            let input: ChannelOnly = arguments(tool, input)?;
            service.archive_channel_aloud(&channel_of(hands, input.channel_id)?, thread)?;
            "Channel archived, and shown to the master with an undo.".to_owned()
        }
        "list_settings" => to_json(&service.setting_views()?)?,
        "change_setting" => {
            let input: ChangeSetting = arguments(tool, input)?;
            let scope = match (input.project, input.channel_id) {
                (_, Some(id)) => SettingScope::Channel { id },
                (Some(name), None) => SettingScope::Project { name },
                (None, None) => SettingScope::Everywhere,
            };
            service.ask_setting(
                SettingInput {
                    key: input.key,
                    value: input.value,
                    scope,
                },
                thread,
            )?
        }
        "show_card" => {
            let input: ShowCard = arguments(tool, input)?;
            required("title", &input.content.title)?;
            // The others stand for something Atlas holds itself: an agent, an action, a setting.
            if !matches!(
                input.kind,
                CardKind::Question | CardKind::Plan | CardKind::Result | CardKind::Exploration
            ) {
                refuse!(
                    "kind : question, plan, result ou exploration",
                    "kind: question, plan, result or exploration"
                );
            }
            let content = CardContent {
                command: None,
                step_id: None,
                version: None,
                setting: None,
                launch_id: None,
                ..input.content
            };
            service.post_card_message(
                NewCard {
                    channel_id: hands.thread.clone(),
                    agent_id: None,
                    kind: input.kind,
                    content,
                },
                "",
            )?;
            "The master sees the card: do not repeat it. His answer comes back as his next message.".to_owned()
        }
        "suggest_replies" => {
            let input: SuggestReplies = arguments(tool, input)?;
            if input.replies.len() > SUGGESTION_LIMIT || input.replies.iter().any(|reply| reply.trim().is_empty()) {
                refuse!(
                    "replies : {SUGGESTION_LIMIT} au plus, aucune vide",
                    "replies: {SUGGESTION_LIMIT} at most, none empty"
                );
            }
            if let Some(notes) = &hands.actions {
                notes.lock().unwrap_or_else(PoisonError::into_inner).suggestions = input.replies;
            }
            "Offered under your answer.".to_owned()
        }
        "cancel_launch" => {
            let input: LaunchOnly = arguments(tool, input)?;
            service.cancel_launch(&input.launch_id)?;
            "Planned launch cancelled.".to_owned()
        }
        "list_tasks" => {
            let input: ListTasks = arguments(tool, input)?;
            let lines: Vec<String> = service
                .tasks_for_sessions()?
                .iter()
                .filter(|task| task.state.is_open() != input.ended)
                .map(|task| describe_task_line(service, task))
                .collect();
            if lines.is_empty() {
                "No task.".to_owned()
            } else {
                lines.join("\n")
            }
        }
        "save_task" => {
            let id = input.get("taskId").and_then(Value::as_str).map(str::to_owned);
            service.save_task(id.as_deref(), arguments(tool, input)?)?
        }
        "merge_tasks" => {
            let input: MergeTasks = arguments(tool, input)?;
            service.merge_tasks(&input.task_id, &input.into)?
        }
        "decide_task" => {
            let input: DecideTask = arguments(tool, input)?;
            let decision = match input.decision {
                DecisionName::Start => TaskDecision::Start,
                DecisionName::Later => TaskDecision::Later { at: input.at },
                DecisionName::Done => TaskDecision::Done,
                DecisionName::Drop => TaskDecision::Drop,
                DecisionName::Reopen => TaskDecision::Reopen,
            };
            match service.decide_task(&input.task_id, &decision)? {
                None => "Task updated.".to_owned(),
                Some(message) => {
                    hands.orchestrator.say(message)?;
                    "Task handed to its channel, whose session does it.".to_owned()
                }
            }
        }
        "list_habits" => to_json(&service.habit_views()?)?,
        "save_habit" => {
            let id = input.get("habitId").and_then(Value::as_str).map(str::to_owned);
            // An errand has no conversation: the settings show what it understood.
            let is_in_conversation = hands.actions.is_some();
            service.save_habit(id.as_deref(), arguments(tool, input)?, thread, is_in_conversation)?
        }
        "remove_habit" => {
            let input: HabitOnly = arguments(tool, input)?;
            service.remove_habit(&input.habit_id)?;
            "Habit removed.".to_owned()
        }
        _ => return Ok(None),
    }))
}

async fn call_orchestrator_tool(hands: &Hands, tool: &str, input: Value) -> Result<String> {
    if let Some(answer) = call_thread_tool(hands, tool, input.clone())? {
        return Ok(answer);
    }
    let (service, store) = (&hands.service, &hands.store);
    let projects = service.projects();
    let line = |agent: &AgentRecord| describe_agent_line(agent, service.has_live_session(&agent.id));
    match tool {
        "add_repo_note" => {
            let input: RepoNote = arguments(tool, input)?;
            match input.repo.as_deref().filter(|repo| !repo.is_empty()) {
                Some(repo) => to_json(&projects.add_note(repo, &input.note)?.notes),
                None => to_json(&projects.add_global_note(&input.note)?),
            }
        }
        "set_repo_notes" => {
            let input: RepoNotes = arguments(tool, input)?;
            match input.repo.as_deref().filter(|repo| !repo.is_empty()) {
                Some(repo) => to_json(&projects.set_notes(repo, &input.notes)?.notes),
                None => to_json(&projects.set_global_notes(&input.notes)?),
            }
        }
        "set_repo_setup" => {
            let input: RepoSetup = arguments(tool, input)?;
            to_json(&projects.set_setup(&input.repo, input.command.as_deref())?)
        }
        "list_repos" => {
            to_json(&json!({ "notesForAllProjects": projects.list_global_notes()?, "repos": projects.list()? }))
        }
        "add_repo" => {
            let repo = projects.add(arguments::<RepoInput>(tool, input)?).await?;
            service.ensure_upkeep_channels()?;
            to_json(&repo)
        }
        "remove_repo" => {
            let input: Named = arguments(tool, input)?;
            projects.remove(&input.name)?;
            service.ensure_upkeep_channels()?;
            Ok(format!("Project {} removed.", input.name))
        }
        "list_agents" => {
            let lines: Vec<String> = store.list_agents(false)?.iter().map(line).collect();
            Ok(if lines.is_empty() {
                "No agent.".to_owned()
            } else {
                lines.join("\n")
            })
        }
        "get_agent" => {
            let input: AgentOnly = arguments(tool, input)?;
            let agent = require_agent(store, &input.agent_id)?;
            let mut detail = serde_json::to_value(to_agent_view(&agent, &service.catalogue()))?;
            if let Some(fields) = detail.as_object_mut() {
                // The report is for the master: the orchestrator reads the step fields it needs elsewhere, not twice.
                fields.remove("report");
                // The sums are for the master's popover: the steps already tell the orchestrator.
                fields.remove("summary");
                fields.insert("note".to_owned(), json!(agent.note));
                fields.insert(
                    "sessions".to_owned(),
                    serde_json::to_value(store.list_sessions(&agent.id)?)?,
                );
            }
            to_json(&detail)
        }
        "launch_agent" => launch_agent(hands, input).await,
        "start_launch" => {
            let input: LaunchOnly = arguments(tool, input)?;
            service.start_launch(&input.launch_id).await?;
            Ok("Launched, without waiting for its conditions.".to_owned())
        }
        "approve_step" => {
            let input: ApproveStep = arguments(tool, input)?;
            required("reason", &input.reason)?;
            require_agent(store, &input.agent_id)?;
            let agent = if input.approved {
                service.approve_step(&input.agent_id, &input.reason, input.steps.as_deref())?
            } else {
                service.reject_step(&input.agent_id, &input.reason)?
            };
            Ok(format!("Decision recorded. {}", line(&agent)))
        }
        "set_workflow" => {
            let input: ChangeWorkflow = arguments(tool, input)?;
            required("reason", &input.reason)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Workflow changed. {}",
                line(&service.set_workflow(&input.agent_id, &input.steps, &input.reason)?)
            ))
        }
        "stop_agent" => {
            let input: StopAgent = arguments(tool, input)?;
            required("reason", &input.reason)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Agent stopped. {}",
                describe_agent_line(&service.stop(&input.agent_id, &input.reason)?, false)
            ))
        }
        "jump_to_step" => {
            let input: ChangeWorkflow = arguments(tool, input)?;
            required("reason", &input.reason)?;
            if input.steps.is_empty() {
                refuse!("steps : au moins une brique", "steps: at least one brick");
            }
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Agent moved on. {}",
                line(&service.jump_to(&input.agent_id, &input.steps, &input.reason)?)
            ))
        }
        "archive_agent" => {
            let input: AgentOnly = arguments(tool, input)?;
            require_agent(store, &input.agent_id)?;
            service.archive(&input.agent_id)?;
            Ok("Agent archived.".to_owned())
        }
        "resume_agent" => {
            let input: ResumeAgent = arguments(tool, input)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Session reopened. {}",
                describe_agent_line(&service.resume(&input.agent_id, input.prompt)?, true)
            ))
        }
        "restart_agent" => {
            let input: AgentOnly = arguments(tool, input)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "New session. {}",
                describe_agent_line(&service.restart(&input.agent_id)?, true)
            ))
        }
        "read_agent_terminal" => {
            let input: ReadTerminal = arguments(tool, input)?;
            let lines = input.lines.unwrap_or(DEFAULT_TERMINAL_LINES);
            if !TERMINAL_LINES.contains(&lines) {
                refuse!(
                    "lines : entre {} et {}",
                    "lines: between {} and {}",
                    TERMINAL_LINES.start(),
                    TERMINAL_LINES.end()
                );
            }
            require_agent(store, &input.agent_id)?;
            let (command_line, screen) = service.read_terminal(&input.agent_id, lines)?;
            let screen = if screen.is_empty() { "(empty screen)" } else { &screen };
            Ok(format!(
                "Launch command:\n{command_line}\n\nEnd of the screen:\n{screen}"
            ))
        }
        "send_to_agent" => {
            let input: SendToAgent = arguments(tool, input)?;
            required("text", &input.text)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Message delivered. {}",
                line(&service.send_to_agent(&input.agent_id, &input.text)?)
            ))
        }
        "propose_catalogue_change" => {
            let input: ProposeCatalogueChange = arguments(tool, input)?;
            service.propose_catalogue_change(input.change, &input.reason)
        }
        "notify_master" => {
            let input: NotifyMaster = arguments(tool, input)?;
            required("text", &input.text)?;
            service.warn_master(&input.text, input.agent_id.as_deref())?;
            Ok("Master warned.".to_owned())
        }
        "broadcast" => {
            let input: Broadcast = arguments(tool, input)?;
            required("text", &input.text)?;
            Ok(format!(
                "Message broadcast to {} agent(s).",
                service.broadcast(&input.text)?
            ))
        }
        _ => Err(Error::refusal(format!("MCP error -32602: Tool {tool} not found"))),
    }
}

/// What a tool of the orchestrator that succeeded has done, as the master reads it; none for one
/// that only reads.
fn describe_action(tool: &str, input: &Value, store: &Store) -> Result<Option<String>> {
    let text = |field: &str| input.get(field).and_then(Value::as_str).unwrap_or_default();
    let ticket = || -> Result<String> {
        let agent = store.get_agent(text("agentId"))?;
        Ok(agent.map_or_else(|| text("agentId").to_owned(), |agent| agent.ticket_ref))
    };
    let repo = text("repo");
    Ok(Some(match tool {
        "add_repo_note" if repo.is_empty() => tr!(
            "Note ajoutée à la mémoire de tous les projets",
            "Note added to the memory of all the projects"
        ),
        "add_repo_note" => tr!(
            "Note ajoutée à la mémoire du projet {repo}",
            "Note added to the memory of the project {repo}"
        ),
        "set_repo_notes" if repo.is_empty() => tr!(
            "Mémoire de tous les projets réécrite",
            "Memory of all the projects rewritten"
        ),
        "set_repo_notes" => tr!(
            "Mémoire du projet {repo} réécrite",
            "Memory of the project {repo} rewritten"
        ),
        "set_repo_setup" => tr!(
            "Commande d'installation du projet {repo} modifiée",
            "Setup command of the project {repo} changed"
        ),
        "add_repo" => tr!("Projet {} déclaré", "Project {} declared", text("name")),
        "remove_repo" => tr!("Projet {} retiré", "Project {} removed", text("name")),
        "launch_agent" => {
            let what = if text("ticketRef").is_empty() {
                text("title")
            } else {
                text("ticketRef")
            };
            let is_kept = input
                .get("after")
                .and_then(Value::as_array)
                .is_some_and(|after| !after.is_empty())
                || text("size") == "large";
            if is_kept {
                tr!("Lancement de {what} demandé", "Launch of {what} asked for")
            } else {
                tr!("Agent lancé sur {what}", "Agent launched on {what}")
            }
        }
        "start_launch" => tr!("Lancement prévu démarré", "Planned launch started"),
        "cancel_launch" => tr!("Lancement prévu annulé", "Planned launch cancelled"),
        "save_task" => tr!("Tâche notée", "Task written down"),
        "merge_tasks" => tr!("Deux tâches réunies", "Two tasks merged"),
        "decide_task" => tr!("Tâche mise à jour", "Task updated"),
        "save_habit" => tr!("Habitude notée", "Habit kept"),
        "remove_habit" => tr!("Habitude retirée", "Habit removed"),
        "create_channel" => tr!("Channel {} ouvert", "Channel {} opened", text("title")),
        "route_message" => tr!("Message transmis à un channel", "Message handed to a channel"),
        "describe_channel" => tr!(
            "Description d'un channel mise à jour",
            "Description of a channel updated"
        ),
        "archive_channel" => tr!("Channel archivé", "Channel archived"),
        "change_setting" => tr!("Réglage {} demandé", "Setting {} asked for", text("key")),
        "show_card" => tr!("Carte affichée", "Card shown"),
        "approve_step" if input.get("approved").and_then(Value::as_bool) == Some(false) => {
            tr!(
                "Étape de {} renvoyée à l'agent",
                "Step of {} sent back to the agent",
                ticket()?
            )
        }
        "approve_step" => tr!("Étape de {} validée", "Step of {} approved", ticket()?),
        "set_workflow" => tr!("Parcours de {} modifié", "Workflow of {} changed", ticket()?),
        "stop_agent" => tr!("Agent {} arrêté", "Agent {} stopped", ticket()?),
        "jump_to_step" => tr!(
            "Agent {} déplacé à une autre étape",
            "Agent {} moved to another step",
            ticket()?
        ),
        "archive_agent" => tr!("Agent {} archivé", "Agent {} archived", ticket()?),
        "resume_agent" => tr!("Session de {} rouverte", "Session of {} reopened", ticket()?),
        "restart_agent" => tr!("Nouvelle session pour {}", "New session for {}", ticket()?),
        "send_to_agent" => tr!("Message envoyé à {}", "Message sent to {}", ticket()?),
        "propose_catalogue_change" => tr!("Changement du catalogue proposé", "Change to the catalogue proposed"),
        "notify_master" => tr!("Avertissement posté dans le fil", "Warning posted in the thread"),
        "broadcast" => tr!(
            "Message diffusé aux agents actifs",
            "Message broadcast to the active agents"
        ),
        _ => return Ok(None),
    }))
}

impl McpServer {
    fn tools(&self) -> &'static Value {
        match self {
            Self::Agent { .. } => &AGENT_TOOLS,
            Self::Orchestrator(_) => &ORCHESTRATOR_TOOLS,
        }
    }

    async fn call_tool(&self, tool: &str, input: Value) -> Result<String> {
        match self {
            Self::Agent {
                service,
                agent_id,
                session_id,
            } => {
                // A session closing while the next one starts would otherwise take its step too.
                if let Some(session_id) = session_id
                    && !service.is_live_session(agent_id, session_id)?
                {
                    return Err(Error::refusal(
                        "Atlas closed this session and the work goes on in another one: stop here and do nothing more.",
                    ));
                }
                call_agent_tool(service, agent_id, tool, input).await
            }
            Self::Orchestrator(hands) => {
                let answer = call_orchestrator_tool(hands, tool, input.clone()).await?;
                if let Some(notes) = &hands.actions
                    && let Some(action) = describe_action(tool, &input, &hands.store)?
                {
                    notes
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .actions
                        .push(action);
                }
                Ok(answer)
            }
        }
    }

    /// The answer to one JSON-RPC message; none for a notification, which expects no answer.
    async fn answer(&self, message: &Value) -> Option<Value> {
        let id = message.get("id").filter(|id| !id.is_null())?.clone();
        let failure =
            |code: i32, text: String| json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text } });
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Some(failure(INVALID_REQUEST, "Invalid Request".to_owned()));
        };
        let params = message.get("params");
        let result = match method {
            "initialize" => {
                let version = params
                    .and_then(|params| params.get("protocolVersion"))
                    .and_then(Value::as_str);
                json!({
                    "protocolVersion": version.unwrap_or(DEFAULT_PROTOCOL_VERSION),
                    "capabilities": { "tools": { "listChanged": true } },
                    "serverInfo": { "name": SERVER_NAME, "version": DAEMON_VERSION },
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({ "tools": self.tools() }),
            "tools/call" => {
                let tool = params
                    .and_then(|params| params.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let input = params
                    .and_then(|params| params.get("arguments"))
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match self.call_tool(tool, input).await {
                    Ok(text) => json!({ "content": [{ "type": "text", "text": text }] }),
                    // An assert_fixture refusal is a tool error the model can read; anything else is a bug and surfaces as one.
                    Err(Error::Refusal(text)) => {
                        json!({ "content": [{ "type": "text", "text": text }], "isError": true })
                    }
                    Err(Error::Internal(text)) => {
                        tracing::error!("{}", tr!("outil {tool} : {text}", "tool {tool}: {text}"));
                        return Some(failure(INTERNAL_ERROR, text));
                    }
                }
            }
            _ => return Some(failure(METHOD_NOT_FOUND, "Method not found".to_owned())),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    /// Handles the body of one POST: a message or a batch of them. None when nothing expects an answer.
    pub async fn handle(&self, body: Value) -> Option<Value> {
        let Value::Array(messages) = body else {
            return self.answer(&body).await;
        };
        let mut answers = Vec::new();
        for message in &messages {
            answers.extend(self.answer(message).await);
        }
        (!answers.is_empty()).then_some(Value::Array(answers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brick::Effort;
    use crate::fixtures::{assert_fixture, review_agent};

    #[test]
    fn describes_an_agent_on_one_line_as_the_orchestrator_reads_it() {
        let agent = AgentRecord {
            status: crate::contract::AgentStatus::Blocked,
            status_reason: Some("arrêté : test".to_owned()),
            ..review_agent()
        };
        assert_fixture(&describe_agent_line(&agent, false), "agent-line.txt");
    }

    #[test]
    fn the_orchestrator_places_the_catalogue_in_the_folder_of_its_channel() {
        for (channel, folder) in [(Channel::Stable, "(~/.atlas)"), (Channel::Beta, "(~/.atlas-beta)")] {
            let tools = parse_tools(ORCHESTRATOR_TOOLS_SOURCE, channel).to_string();
            assert!(tools.contains(folder), "{tools}");
            assert!(!tools.contains("{home}"), "{tools}");
        }
    }

    #[test]
    fn lets_the_orchestrator_launch_on_several_repositories() {
        let tools = ORCHESTRATOR_TOOLS.as_array().expect("array");
        let launch = tools.iter().find(|tool| tool["name"] == "launch_agent").expect("tool");
        let properties = &launch["inputSchema"]["properties"];
        assert_eq!(
            (&properties["repos"]["type"], &properties["repos"]["items"]["type"]),
            (&json!("array"), &json!("string"))
        );
        assert!(properties.get("repo").is_none());
    }

    #[test]
    fn takes_each_planned_step_as_a_brick_id_or_with_its_model_and_effort() {
        let efforts = serde_json::to_value(schemars::schema_for!(Effort)).expect("schema");
        let tools = ORCHESTRATOR_TOOLS.as_array().expect("array");
        for name in ["launch_agent", "approve_step", "set_workflow", "jump_to_step"] {
            let tool = tools.iter().find(|tool| tool["name"] == name).expect("tool");
            let properties = &tool["inputSchema"]["properties"];
            let [id, object] = [0, 1].map(|index| &properties["steps"]["items"]["anyOf"][index]);
            assert_eq!(id["type"], "string", "{name}");
            assert_eq!(
                (&object["type"], &object["required"], &object["additionalProperties"]),
                (&json!("object"), &json!(["brick"]), &json!(false)),
                "{name}"
            );
            let fields = &object["properties"];
            assert_eq!(
                (&fields["brick"]["type"], &fields["model"]["type"]),
                (&json!("string"), &json!("string")),
                "{name}"
            );
            assert_eq!(fields["effort"]["enum"], efforts["enum"], "{name}");
            assert!(properties.get("taskModel").is_none(), "{name}");
        }
    }

    #[test]
    fn ships_every_tool_with_a_description_and_an_object_schema() {
        for (tools, count) in [(&*AGENT_TOOLS, 10), (&*ORCHESTRATOR_TOOLS, 40)] {
            let tools = tools.as_array().expect("array");
            assert_eq!(tools.len(), count);
            for tool in tools {
                assert!(tool["name"].as_str().is_some_and(|name| !name.is_empty()));
                assert!(
                    tool["description"]
                        .as_str()
                        .is_some_and(|description| !description.is_empty())
                );
                assert_eq!(tool["inputSchema"]["type"], "object");
                assert_eq!(tool["_meta"][ALWAYS_LOAD_META], true, "{}", tool["name"]);
            }
        }
    }

    /// Calls every tool of a server with no argument: whatever it answers, it must not be "not found".
    async fn unknown_tools(server: McpServer) -> Vec<String> {
        let mut unknown = Vec::new();
        for tool in server.tools().as_array().expect("tools") {
            let name = tool["name"].as_str().expect("name");
            if let Err(Error::Refusal(message)) = server.call_tool(name, json!({})).await
                && message.ends_with("not found")
            {
                unknown.push(name.to_owned());
            }
        }
        unknown
    }

    #[tokio::test]
    async fn words_what_every_tool_that_acts_has_done_and_nothing_for_one_that_reads() {
        // The replies offered under an answer go with it: a run that is stopped offers none.
        const READ_ONLY: [&str; 10] = [
            "list_habits",
            "list_tasks",
            "list_repos",
            "list_agents",
            "get_agent",
            "read_agent_terminal",
            "list_channels",
            "read_channel",
            "list_settings",
            "suggest_replies",
        ];
        let env = crate::testing::Env::new();
        let agent = env.launch_default().await;
        let input =
            json!({ "agentId": agent.id, "ticketRef": "PROJ-9", "repo": "shop", "name": "shop", "title": "Panier" });
        let describe = |tool: &str| describe_action(tool, &input, &env.store).expect("description");
        for tool in ORCHESTRATOR_TOOLS.as_array().expect("tools") {
            let name = tool["name"].as_str().expect("name");
            assert_eq!(describe(name).is_none(), READ_ONLY.contains(&name), "{name}");
        }
        assert_eq!(describe("launch_agent").as_deref(), Some("Agent lancé sur PROJ-9"));
        assert_eq!(describe("stop_agent").as_deref(), Some("Agent PROJ-224 arrêté"));
        assert_eq!(describe("remove_repo").as_deref(), Some("Projet shop retiré"));
        assert_eq!(
            describe("add_repo_note").as_deref(),
            Some("Note ajoutée à la mémoire du projet shop")
        );
        let sent_back = json!({ "agentId": agent.id, "approved": false });
        assert_eq!(
            describe_action("approve_step", &sent_back, &env.store)
                .expect("description")
                .as_deref(),
            Some("Étape de PROJ-224 renvoyée à l'agent")
        );
        crate::language::speak(crate::language::Language::En);
        assert_eq!(describe("launch_agent").as_deref(), Some("Agent launched on PROJ-9"));
        assert_eq!(describe("add_repo").as_deref(), Some("Project shop declared"));
    }

    #[tokio::test]
    async fn answers_every_tool_it_publishes() {
        let env = crate::testing::Env::new();
        let agent = env.launch_default().await;
        let for_agent = McpServer::Agent {
            service: env.service.clone(),
            agent_id: agent.id,
            session_id: None,
        };
        assert_eq!(unknown_tools(for_agent).await, Vec::<String>::new());
        assert_eq!(unknown_tools(env.tools(None)).await, Vec::<String>::new());
    }
}
