// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The MCP servers of the daemon, served over stateless Streamable HTTP with JSON answers: the
//! workflow tools an agent pulls its work from, the orchestrator's hands on the factory, and what
//! the discussion of a merge request may read.
//!
//! The tools and their input schemas are the published contract in `assets/*-tools.json`.

mod agent;
mod discussion;
mod orchestrator;

use std::sync::{LazyLock, PoisonError};

use atlas_link::Channel;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::contract::{DAEMON_VERSION, StepState};
use crate::error::{Error, Result, refuse};
use crate::language::tr;
use crate::orchestrator::{Orchestrator, RunActions, ThreadId};
use crate::service::AgentService;
use crate::store::{AgentRecord, ChannelRecord, Store};

use self::agent::call_agent_tool;
use self::discussion::call_discussion_tool;
use self::orchestrator::{call_orchestrator_tool, describe_action};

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
static DISCUSSION_TOOLS: LazyLock<Value> =
    LazyLock::new(|| parse_tools(include_str!("../assets/discussion-tools.json"), atlas_link::CHANNEL));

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
    /// What the discussion of a merge request may read, and its way to the channel of the work.
    Discussion(Box<(Hands, ChannelRecord)>),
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
    let ticket = agent.ticket().map(|ticket| format!("{ticket} | ")).unwrap_or_default();
    format!(
        "{ticket}{} | project {}{channel} | {}{reason} | session {} | {} | agentId {}",
        agent.title,
        agent.repo_name,
        agent.status.as_str(),
        if is_session_open { "open" } else { "closed" },
        path.join(" > "),
        agent.id
    )
}

impl McpServer {
    fn tools(&self) -> &'static Value {
        match self {
            Self::Agent { .. } => &AGENT_TOOLS,
            Self::Orchestrator(_) => &ORCHESTRATOR_TOOLS,
            Self::Discussion(_) => &DISCUSSION_TOOLS,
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
            Self::Discussion(held) => {
                let (hands, discussion) = &**held;
                call_discussion_tool(hands, discussion, tool, input).await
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
        for (tools, count) in [(&*AGENT_TOOLS, 12), (&*ORCHESTRATOR_TOOLS, 45), (&*DISCUSSION_TOOLS, 4)] {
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
        const READ_ONLY: [&str; 11] = [
            "list_habits",
            "try_habit_script",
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
