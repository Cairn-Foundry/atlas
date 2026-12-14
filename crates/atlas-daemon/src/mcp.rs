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
    CatalogueChange, CreateAgentInput, DAEMON_VERSION, PlannedStep, RepoInput, StepState, inline_issues,
};
use crate::error::{Error, Result, refuse};
use crate::language::tr;
use crate::orchestrator::RunActions;
use crate::service::{AgentService, CompleteStepInput};
use crate::store::{AgentRecord, Store, to_agent_view};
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
    Orchestrator {
        service: AgentService,
        store: Store,
        /// Where what the tools do is noted, for the queued run the master may stop.
        actions: Option<RunActions>,
    },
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
    let feature = agent
        .feature
        .as_ref()
        .map(|feature| format!(" | feature {} (featureId {})", feature.title, feature.id))
        .unwrap_or_default();
    format!(
        "{} | {} | project {}{feature} | {}{reason} | session {} | {} | agentId {}",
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
            service.ask_user(agent_id, &input.question)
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
#[serde(rename_all = "camelCase")]
struct CreateFeature {
    title: String,
    epic_ref: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetAgentFeature {
    agent_id: String,
    feature_id: Option<String>,
}

#[derive(Deserialize)]
struct Broadcast {
    text: String,
}

async fn call_orchestrator_tool(service: &AgentService, store: &Store, tool: &str, input: Value) -> Result<String> {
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
        "add_repo" => to_json(&projects.add(arguments::<RepoInput>(tool, input)?).await?),
        "remove_repo" => {
            let input: Named = arguments(tool, input)?;
            projects.remove(&input.name)?;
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
        "launch_agent" => {
            let input = arguments::<CreateAgentInput>(tool, input)?
                .validated()
                .map_err(|issues| Error::refusal(inline_issues(&issues, true)))?;
            if input.steps.is_none() {
                refuse!("steps : le parcours est requis", "steps: the workflow is required");
            }
            if input.reason.is_none() {
                refuse!(
                    "reason : la raison du parcours est requise",
                    "reason: the reason for the workflow is required"
                );
            }
            let agent = service.launch(input).await?;
            Ok(format!("Launched. {}", describe_agent_line(&agent, true)))
        }
        "create_feature" => {
            let input: CreateFeature = arguments(tool, input)?;
            let feature = service.create_feature(&input.title, input.epic_ref.as_deref())?;
            Ok(format!("Feature created. featureId {}", feature.id))
        }
        "set_agent_feature" => {
            let input: SetAgentFeature = arguments(tool, input)?;
            require_agent(store, &input.agent_id)?;
            let feature_id = input.feature_id.as_deref().filter(|feature_id| !feature_id.is_empty());
            Ok(format!(
                "Feature changed. {}",
                line(&service.set_feature(&input.agent_id, feature_id)?)
            ))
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
        "launch_agent" => tr!("Agent lancé sur {}", "Agent launched on {}", text("ticketRef")),
        "create_feature" => tr!("Feature {} créée", "Feature {} created", text("title")),
        "set_agent_feature" => tr!("Feature de {} modifiée", "Feature of {} changed", ticket()?),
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
            Self::Orchestrator { .. } => &ORCHESTRATOR_TOOLS,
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
            Self::Orchestrator {
                service,
                store,
                actions: None,
            } => call_orchestrator_tool(service, store, tool, input).await,
            Self::Orchestrator {
                service,
                store,
                actions: Some(actions),
            } => {
                let answer = call_orchestrator_tool(service, store, tool, input.clone()).await?;
                if let Some(action) = describe_action(tool, &input, store)? {
                    actions.lock().unwrap_or_else(PoisonError::into_inner).push(action);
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
        for (tools, count) in [(&*AGENT_TOOLS, 8), (&*ORCHESTRATOR_TOOLS, 23)] {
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
        const READ_ONLY: [&str; 4] = ["list_repos", "list_agents", "get_agent", "read_agent_terminal"];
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
        let for_orchestrator = McpServer::Orchestrator {
            service: env.service.clone(),
            store: env.store.clone(),
            actions: None,
        };
        assert_eq!(unknown_tools(for_agent).await, Vec::<String>::new());
        assert_eq!(unknown_tools(for_orchestrator).await, Vec::<String>::new());
    }
}
