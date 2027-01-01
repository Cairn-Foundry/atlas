// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The public contract of the daemon: what its HTTP API and WebSockets carry, as the daemon and its
//! clients both read it.

use atlas_i18n::tr;
use serde::{Deserialize, Deserializer, Serialize};

pub use atlas_i18n::Language;

mod agents;
mod channels;
mod deliveries;
mod effort;
mod forges;
mod habits;
mod jira;
mod launch;
mod merge_requests;
mod messages;
mod projects;
mod quota;
mod settings;
mod tasks;
mod usage;

pub use agents::*;
pub use channels::*;
pub use deliveries::*;
pub use effort::*;
pub use forges::*;
pub use habits::*;
pub use jira::*;
pub use launch::*;
pub use merge_requests::*;
pub use messages::*;
pub use projects::*;
pub use quota::*;
pub use settings::*;
pub use tasks::*;
pub use usage::*;

/// The channel of an agent, as its view names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelRef {
    pub id: String,
    pub title: String,
    /// Reference of its ticket or epic in the tracker, when there is one.
    pub ticket_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrickSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Reasoning effort the brick declares, if it declares one.
    pub effort: Option<Effort>,
    /// Prompt cache TTL the sessions of the brick run with; none for a brick that opens no session.
    pub cache_ttl: Option<CacheTtl>,
    /// Out of service: offered to no new workflow, nor added by the daemon.
    pub is_disabled: bool,
    /// Run by the daemon itself: the watch of the merge requests.
    pub is_watch: bool,
    /// Review and watch bricks: passes allowed before the user is asked.
    pub max_passes: Option<u32>,
    /// Review and watch bricks: the bricks that alternate with their passes, in order; empty for the others.
    pub fixed_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// The language the daemon speaks, which the page speaks too.
    pub language: Language,
    /// The catalogue, for the names of the steps.
    pub bricks: Vec<BrickSummary>,
    /// The declared projects, which the user can mention with @.
    pub projects: Vec<ProjectSummary>,
    /// Agents on the board: archived ones are left out.
    pub agents: Vec<AgentView>,
    /// The channels that are open.
    pub channels: Vec<ChannelView>,
    pub archived_channel_count: u32,
    /// The latest messages of the main thread.
    pub messages: Vec<ChatMessage>,
    /// The cards that are open in any thread, and those the main thread shows.
    pub cards: Vec<CardView>,
    /// The threads where a session is thinking.
    pub activities: Vec<ThreadActivity>,
    /// The tasks that are open, then the latest that are over.
    pub tasks: Vec<TaskView>,
    pub habits: Vec<HabitView>,
    pub quota: QuotaView,
    /// The open merge requests of the agents, the safest to merge first.
    pub deliveries: Vec<DeliveryView>,
    pub approval_record: ApprovalRecord,
    pub onboarding: OnboardingStep,
    /// The value of every setting, for the scopes that set one and for everywhere.
    pub settings: Vec<SettingView>,
    /// True while Atlas keeps the machine awake for the agents still in their workflow.
    pub is_keeping_awake: bool,
}

/// Body of `POST /api/bricks`: a brick the user describes in the settings.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrickInput {
    pub name: String,
    /// What it does and when to use it: all the orchestrator reads to put it in a workflow.
    pub description: String,
    pub instructions: String,
    /// What the agent hands back at its end.
    pub result: String,
    pub model: String,
    /// Whether its end waits for the user.
    pub needs_approval: bool,
}

/// Body of `POST /api/bricks/:id/enabled`:the user puts a brick out of service or back in.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrickEnabledInput {
    pub is_enabled: bool,
}

/// Body of `POST /api/bricks/:id/cache-ttl`: the user picks the prompt cache TTL of a brick.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrickCacheTtlInput {
    pub cache_ttl: CacheTtl,
}

/// Body of `POST /api/language`: the language the user picks for the whole factory.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct LanguageInput {
    pub language: Language,
}

/// Messages pushed on `GET /ws`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerEvent {
    Snapshot {
        snapshot: Box<Snapshot>,
    },
    Agent {
        agent: Box<AgentView>,
    },
    /// The agent left the board.
    Archived {
        #[serde(rename = "agentId")]
        agent_id: String,
    },
    Message {
        message: Box<ChatMessage>,
    },
    /// What the session of a thread is doing changed.
    Activity {
        activity: ThreadActivity,
    },
    /// A channel was opened, archived, or changed.
    Channel {
        channel: Box<ChannelView>,
        #[serde(rename = "archivedCount")]
        archived_count: u32,
    },
    #[serde(rename = "channelRemoved")]
    ChannelRemoved {
        #[serde(rename = "channelId")]
        channel_id: String,
        #[serde(rename = "archivedCount")]
        archived_count: u32,
    },
    Card {
        card: Box<CardView>,
    },
    /// What was decided or what waits in a channel changed: the whole of it.
    Notes {
        #[serde(rename = "channelId")]
        channel_id: String,
        decisions: Vec<DecisionView>,
        launches: Vec<PlannedLaunchView>,
    },
    Task {
        task: Box<TaskView>,
    },
    /// A habit changed: all of them.
    Habits {
        habits: Vec<HabitView>,
    },
    /// What is used of the subscription, or a limit, changed.
    Quota {
        quota: QuotaView,
    },
    /// A merge request, or what was decided about it, changed: all of them.
    #[serde(rename_all = "camelCase")]
    Deliveries {
        deliveries: Vec<DeliveryView>,
        approval_record: ApprovalRecord,
    },
    /// A setting changed: all of them.
    Settings {
        settings: Vec<SettingView>,
    },
    Onboarding {
        step: OnboardingStep,
    },
    /// Messages left the thread, withdrawn by the user.
    #[serde(rename = "messagesRemoved")]
    MessagesRemoved {
        #[serde(rename = "messageIds")]
        message_ids: Vec<String>,
    },
    /// Atlas started or stopped keeping the machine awake.
    #[serde(rename = "keepingAwake")]
    KeepingAwake {
        #[serde(rename = "isKeepingAwake")]
        is_keeping_awake: bool,
    },
    /// The user started a new conversation: the client empties the chat thread.
    Reset,
}

/// Answer of `GET /api/health`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonHealth {
    pub name: String,
    pub version: String,
}

/// A tool of the machine Atlas relies on, as `GET /api/tools` checks it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolId {
    /// Claude Code, which runs every session and the orchestrator.
    Claude,
    /// Keeps the machine awake while agents work.
    Caffeinate,
    /// Reads and answers the merge requests of GitHub.
    Gh,
    /// Reads and answers the merge requests of GitLab.
    Glab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolState {
    Ready,
    /// Installed, but signed in to no host: a forge tool that cannot read anything.
    SignedOut,
    /// Not found, or it fails to start.
    Unavailable,
    /// The tool does not exist on this system.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolView {
    pub id: ToolId,
    pub state: ToolState,
    /// What the tool said: its version, the accounts it holds, or why it fails.
    pub detail: Option<String>,
}

/// A field that tells "absent" (outer none) from "null" (inner none).
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// One line of at most `max_chars` characters, trimmed; the reason when it is not.
fn single_line(value: &str, max_chars: usize) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(tr!("texte vide", "empty text"));
    }
    if trimmed.chars().count() > max_chars {
        return Err(tr!("{max_chars} caractères au plus", "{max_chars} characters at most"));
    }
    if trimmed.contains('\n') {
        return Err(tr!("une seule ligne", "a single line"));
    }
    Ok(trimmed.to_owned())
}

pub fn is_brick_id(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|character| character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-')
}

/// One problem of an input, with the field it is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub path: String,
    pub message: String,
}

impl Issue {
    pub fn new(path: &str, message: impl Into<String>) -> Self {
        Self {
            path: path.to_owned(),
            message: message.into(),
        }
    }
}

/// Issues on one line, for a refusal read by an agent or the orchestrator.
pub fn inline_issues(issues: &[Issue], is_path_shown: bool) -> String {
    issues
        .iter()
        .map(|issue| {
            if is_path_shown {
                format!("{} : {}", issue.path, issue.message)
            } else {
                issue.message.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ; ")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::messages::MAX_PROJECT_MENTIONS;
    use super::*;

    #[test]
    fn serializes_events_and_actions_as_the_front_reads_them() {
        let action = MessageAction::SaveNote {
            repo: None,
            note: "host".into(),
        };
        assert_eq!(
            serde_json::to_value(&action).expect("json"),
            json!({ "type": "save-note", "repo": null, "note": "host" })
        );
        assert_eq!(
            serde_json::to_value(MessageAction::Session).expect("json"),
            json!({ "type": "session" })
        );
        let archived = ServerEvent::Archived { agent_id: "a1".into() };
        assert_eq!(
            serde_json::to_value(&archived).expect("json"),
            json!({ "type": "archived", "agentId": "a1" })
        );
        assert_eq!(
            serde_json::to_value(ServerEvent::Reset).expect("json"),
            json!({ "type": "reset" })
        );
        let exit = TerminalServerEvent::Exit { code: None };
        assert_eq!(
            serde_json::to_value(&exit).expect("json"),
            json!({ "type": "exit", "code": null })
        );
    }

    #[test]
    fn reads_terminal_client_events_and_refuses_a_zero_size() {
        let resize: TerminalClientEvent =
            serde_json::from_value(json!({ "type": "resize", "cols": 120, "rows": 40 })).expect("resize");
        assert_eq!(resize, TerminalClientEvent::Resize { cols: 120, rows: 40 });
        assert!(
            serde_json::from_value::<TerminalClientEvent>(json!({ "type": "resize", "cols": -1, "rows": 40 })).is_err()
        );
    }

    #[test]
    fn tells_an_absent_setup_from_a_removed_one() {
        let absent: RepoInput = serde_json::from_value(json!({ "name": "atlas", "path": "/repo" })).expect("absent");
        assert_eq!(absent.setup, None);
        let removed: RepoInput =
            serde_json::from_value(json!({ "name": "atlas", "path": "/repo", "setup": null })).expect("removed");
        assert_eq!(removed.setup, Some(None));
    }

    #[test]
    fn validates_a_project_and_names_each_problem() {
        let input = RepoInput {
            name: "my repo".into(),
            path: " ".into(),
            ticket_prefixes: vec!["1X".into()],
            ..RepoInput::default()
        };
        let issues = input.validated().expect_err("issues");
        assert_eq!(
            issues.iter().map(|issue| issue.path.as_str()).collect::<Vec<_>>(),
            ["name", "path", "ticketPrefixes"]
        );
    }

    #[test]
    fn keeps_a_note_on_one_short_line() {
        assert_eq!(
            parse_repo_note("  host is api.test  "),
            Ok("host is api.test".to_owned())
        );
        assert!(parse_repo_note("two\nlines").is_err());
        assert!(parse_repo_note(&"x".repeat(301)).is_err());
        assert!(parse_repo_note("   ").is_err());
    }

    #[test]
    fn bounds_the_projects_a_message_mentions_and_reads_a_body_without_them() {
        let older: PostMessageInput = serde_json::from_value(json!({ "text": "Bonjour" })).expect("body");
        assert!(older.projects.is_empty());
        let with = |projects: Vec<String>| PostMessageInput {
            projects,
            ..older.clone()
        };
        assert!(with(vec!["shop".into(); MAX_PROJECT_MENTIONS]).validated().is_ok());
        let refusal = |projects| inline_issues(&with(projects).validated().expect_err("refused"), true);
        for projects in [vec![String::new()], vec!["shop".into(); MAX_PROJECT_MENTIONS + 1]] {
            assert_eq!(refusal(projects), "projects : vingt projets au plus, noms non vides");
        }
        let _english = atlas_i18n::scoped(Language::En);
        assert_eq!(
            refusal(vec![String::new()]),
            "projects : twenty projects at most, non-empty names"
        );
    }

    #[test]
    fn validates_a_launch() {
        let valid: CreateAgentInput = serde_json::from_value(
            json!({ "ticketRef": "SHOP-1", "steps": ["plan"], "mrUrl": "https://forge.test/mr/1" }),
        )
        .expect("input");
        assert!(valid.validated().is_ok());
        let invalid: CreateAgentInput = serde_json::from_value(
            json!({ "ticketRef": "", "steps": ["Plan"], "startAt": "9x", "branchType": "Feat", "mrUrl": "not a link" }),
        )
        .expect("input");
        let issues = invalid.validated().expect_err("issues");
        assert_eq!(inline_issues(&issues, true).matches(" : ").count(), 5);
        let blank: CreateAgentInput = serde_json::from_value(json!({ "ticketRef": "  " })).expect("input");
        assert_eq!(blank.validated().expect_err("issues")[0].path, "ticketRef");
    }

    #[test]
    fn reads_a_step_as_a_brick_id_or_with_its_own_model_and_effort() {
        let input: CreateAgentInput = serde_json::from_value(json!({
            "ticketRef": "SHOP-1",
            "steps": ["plan", { "brick": "tache", "model": " claude-opus-5-5[1m] ", "effort": "xhigh" }, { "brick": "ship" }],
        }))
        .expect("input");
        assert_eq!(
            input.validated().expect("valid").steps,
            Some(vec![
                PlannedStep::from("plan".to_owned()),
                PlannedStep {
                    brick: "tache".to_owned(),
                    model: Some("claude-opus-5-5[1m]".to_owned()),
                    effort: Some(Effort::Xhigh),
                },
                PlannedStep::from("ship".to_owned()),
            ])
        );
    }

    #[test]
    fn refuses_a_step_with_an_unknown_effort_a_malformed_model_or_an_invalid_brick_id() {
        let read = |step: serde_json::Value| {
            serde_json::from_value::<CreateAgentInput>(json!({ "ticketRef": "SHOP-1", "steps": [step] }))
        };
        for refused in [
            json!({ "brick": "plan", "effort": "ultra" }),
            json!({ "brick": "plan", "model": "  " }),
            json!({ "brick": "plan", "model": "opus; rm" }),
            json!({ "brick": "plan", "model": "x".repeat(101) }),
            json!({ "brick": "plan", "modle": "opus" }),
            json!({ "model": "opus" }),
        ] {
            assert!(read(refused.clone()).is_err(), "{refused}");
        }
        let issues = read(json!({ "brick": "Plan", "model": "opus" }))
            .expect("input")
            .validated()
            .expect_err("issues");
        assert_eq!(issues[0].path, "steps");
    }

    #[test]
    fn validates_the_projects_of_a_launch() {
        let launch = |extra: serde_json::Value| {
            let mut input = json!({ "ticketRef": "SHOP-1" });
            let fields = input.as_object_mut().expect("object");
            fields.extend(extra.as_object().expect("object").clone());
            serde_json::from_value::<CreateAgentInput>(input)
                .expect("input")
                .validated()
        };
        assert_eq!(
            launch(json!({ "repos": [" shop ", "web"] })).expect("valid").repos,
            Some(vec!["shop".to_owned(), "web".to_owned()])
        );
        for refused in [
            json!({ "repos": [] }),
            json!({ "repos": ["shop", " "] }),
            json!({ "repos": ["shop", "shop "] }),
            json!({ "repos": ["shop"], "repoPath": "/repos/shop" }),
        ] {
            let issues = launch(refused.clone()).expect_err("issues");
            assert_eq!((issues.len(), issues[0].path.as_str()), (1, "repos"), "{refused}");
        }
    }
}
