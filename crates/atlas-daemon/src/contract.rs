// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The public contract of the daemon: what its HTTP API and WebSockets carry.
//!
//! These types are the only description of the contract. The tests write one of everything the
//! daemon sends as `contract-sample.json`, which the tests of the desktop client read in full.

use crate::brick::{CacheTtl, Effort};
use crate::language::tr;
use serde::{Deserialize, Deserializer, Serialize};

pub use atlas_i18n::Language;
pub use atlas_link::DAEMON_NAME;

mod agents;
mod channels;
mod deliveries;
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

pub const DAEMON_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Lines of history the daemon keeps for a session's terminal.
pub const TERMINAL_SCROLLBACK_LINES: usize = 5000;

/// Field of `complete_step` that holds a rendering for the user, in Markdown.
pub const REPORT_FIELD: &str = "report";

/// The channel of an agent, as its view names it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelRef {
    pub id: String,
    pub title: String,
    /// Reference of its ticket or epic in the tracker, when there is one.
    pub ticket_ref: Option<String>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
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
#[cfg_attr(test, derive(ts_rs::TS))]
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
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrickEnabledInput {
    pub is_enabled: bool,
}

/// Body of `POST /api/bricks/:id/cache-ttl`: the user picks the prompt cache TTL of a brick.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrickCacheTtlInput {
    pub cache_ttl: CacheTtl,
}

/// Body of `POST /api/language`: the language the user picks for the whole factory.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct LanguageInput {
    pub language: Language,
}

/// Messages pushed on `GET /ws`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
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
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
pub struct DaemonHealth {
    pub name: &'static str,
    pub version: &'static str,
}

/// A tool of the machine Atlas relies on, as `GET /api/tools` checks it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    use indexmap::IndexMap;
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

    /// One of everything the daemon sends to the desktop client, every field filled in: a type
    /// cannot change here without the sample changing, and the tests of the client reading it.
    /// `ATLAS_UPDATE_CONTRACT_SAMPLE=1 cargo test -p atlas-daemon contract_sample` rewrites it.
    #[test]
    fn contract_sample_is_what_the_client_reads() {
        use crate::catalogue::tests::shipped_catalogue;
        use crate::fixtures::review_agent;
        use crate::store::to_agent_view;

        let mut record = review_agent();
        record.steps[0].started_at = Some("2026-01-01T09:00:00.000Z".into());
        record.steps[0].usage = Some(StepUsage {
            input_tokens: 1200,
            output_tokens: 340,
            cache_read_tokens: 5600,
            cache_write_tokens: 78,
        });
        record.steps[0].tool_calls = Some(42);
        record.steps[0].effort = Some(Effort::High);
        record.steps[0]
            .output
            .get_or_insert_default()
            .insert(REPORT_FIELD.to_owned(), "# Rapport".to_owned());
        let catalogue = shipped_catalogue();
        let mut agent = to_agent_view(&record, &catalogue);
        agent.status_reason = Some("Attend une réponse.".into());
        agent.waiting_since = Some("2026-01-01T11:40:00.000Z".into());
        agent.live_session_id = Some("session-1".into());
        agent.summary.tool_calls = Some(42);
        agent.steps[0].findings = Some(2);
        agent.merge_requests = vec![MergeRequestView {
            url: "https://github.test/team/shop/pull/4".into(),
            forge: Some(Forge::Github),
            project: "team/shop".into(),
            number: Some(4),
            title: Some("Renommer le compte".into()),
            state: Some(MergeRequestState::Open),
            pipeline: Some(PipelineState::Running),
            pending_threads: 1,
            answered_threads: 2,
            checked_at: Some("2026-01-01T11:45:00.000Z".into()),
            read_error: Some("accès refusé".into()),
        }];
        let change = |change| MessageAction::ApplyCatalogueChange {
            change,
            decision: Some(CatalogueDecision::Applied),
        };
        let message = ChatMessage {
            id: "message-1".into(),
            role: MessageRole::Assistant,
            sender: None,
            kind: MessageKind::Launch,
            topic: Some(MessageTopic::Review),
            text: "Lancé avec le parcours par défaut.".into(),
            card: Some(MessageCard {
                merge_requests: vec!["https://github.test/team/shop/pull/4".into()],
                detail: Some("un test échoue".into()),
                report: Some("Trois causes trouvées.".into()),
                ticket_ref: Some(agent.ticket_ref.clone()),
                steps: vec![CardStep {
                    name: "Review".into(),
                    state: StepState::Current,
                }],
            }),
            actions: vec![
                MessageAction::Session,
                MessageAction::Link {
                    label: "Ouvrir la MR".into(),
                    url: "https://forge.test/mr/4".into(),
                },
                MessageAction::Resume,
                MessageAction::Archive,
                MessageAction::SaveNote {
                    repo: Some("shop".into()),
                    note: "host".into(),
                },
                MessageAction::SaveNote {
                    repo: None,
                    note: "host".into(),
                },
                change(CatalogueChange::Brick {
                    id: "review".into(),
                    content: "name: Review".into(),
                }),
                change(CatalogueChange::Skill {
                    name: "rust".into(),
                    files: IndexMap::from([("SKILL.md".to_owned(), "# Rust".to_owned())]),
                }),
                change(CatalogueChange::Subagent {
                    name: "relecteur".into(),
                    content: "# Relecteur".into(),
                }),
                change(CatalogueChange::Disable { id: "review".into() }),
                change(CatalogueChange::Enable { id: "review".into() }),
                MessageAction::Channel {
                    channel_id: "channel-1".into(),
                },
                MessageAction::Tasks,
                MessageAction::Habits,
                MessageAction::Deliveries,
                MessageAction::Undo {
                    target: UndoTarget::Habit {
                        habit_id: "habit-1".into(),
                    },
                    is_undone: false,
                },
                MessageAction::Undo {
                    target: UndoTarget::Route {
                        message_id: "message-3".into(),
                    },
                    is_undone: false,
                },
                MessageAction::Undo {
                    target: UndoTarget::Archive {
                        channel_id: "channel-1".into(),
                    },
                    is_undone: true,
                },
                MessageAction::Undo {
                    target: UndoTarget::Setting {
                        change_id: "change-1".into(),
                    },
                    is_undone: false,
                },
            ],
            agent_id: Some(agent.id.clone()),
            channel_id: Some("channel-1".into()),
            card_id: Some("card-1".into()),
            suggestions: vec!["Vas-y".into()],
            created_at: "2026-01-01T10:00:00.000Z".into(),
        };
        let plain = ChatMessage {
            id: "message-2".into(),
            role: MessageRole::User,
            sender: Some(MessageSender::Channel { title: "Panier".into() }),
            kind: MessageKind::Text,
            topic: None,
            text: "Bonjour".into(),
            card: None,
            actions: Vec::new(),
            agent_id: None,
            channel_id: None,
            card_id: None,
            suggestions: Vec::new(),
            created_at: "2026-01-01T10:01:00.000Z".into(),
        };
        let channel = ChannelView {
            id: "channel-1".into(),
            title: "Paiement".into(),
            is_naming: true,
            project: Some("shop".into()),
            ticket_ref: Some("SHOP-1".into()),
            summary: Some("Payer en deux fois.".into()),
            origin: Some("github".into()),
            state: ChannelState::Question,
            state_detail: Some("Attend une réponse".into()),
            waiting_count: 1,
            agent_count: 2,
            active_at: "2026-01-01T10:00:00.000Z".into(),
            archived_at: Some("2026-01-03T10:00:00.000Z".into()),
        };
        let setting = SettingInput {
            key: "tone.style".into(),
            value: Some("direct".into()),
            scope: SettingScope::Project { name: "shop".into() },
        };
        let card = CardView {
            id: "card-1".into(),
            channel_id: Some("channel-1".into()),
            agent_id: Some(agent.id.clone()),
            kind: CardKind::Question,
            state: CardState::Answered,
            content: CardContent {
                title: "Quel prestataire ?".into(),
                body: Some("Deux conviennent.".into()),
                language: Some("rust".into()),
                options: vec![CardOption {
                    label: "Le premier".into(),
                    detail: Some("Déjà en place".into()),
                    is_advised: true,
                }],
                advice: Some("Le premier, déjà en place.".into()),
                sections: vec![StepField {
                    name: "Pourquoi le faire".into(),
                    text: "Demandé souvent.".into(),
                }],
                suggestions: vec!["Pourquoi pas le second ?".into()],
                command: Some("git push".into()),
                step_id: Some("plan".into()),
                version: Some(2),
                merge_requests: vec!["https://github.test/team/shop/pull/4".into()],
                setting: Some(setting.clone()),
                launch_id: Some("launch-1".into()),
                board: Some(ReportBoard {
                    level: ReportLevel::Watch,
                    figures: vec![ReportFigure {
                        value: "3".into(),
                        label: "prestataires comparés".into(),
                        level: ReportLevel::Neutral,
                    }],
                    topics: vec![ReportTopic {
                        title: "Frais".into(),
                        level: ReportLevel::Problem,
                        text: "Ils doublent au-delà de 100 euros.".into(),
                        action: Some("Négocier avant de signer.".into()),
                    }],
                    text: Some("## Frais\n\nDétail.".into()),
                }),
            },
            answer: Some("Le premier".into()),
            created_at: "2026-01-01T10:00:00.000Z".into(),
            updated_at: "2026-01-01T10:05:00.000Z".into(),
        };
        let decision = DecisionView {
            id: "decision-1".into(),
            channel_id: "channel-1".into(),
            agent_id: Some(agent.id.clone()),
            author: DecisionAuthor::Agent,
            subject: "Nom de la table".into(),
            choice: "payments".into(),
            reason: Some("Comme les autres.".into()),
            correction: Some("payment_plans".into()),
            created_at: "2026-01-01T10:00:00.000Z".into(),
        };
        let launch = PlannedLaunchView {
            id: "launch-1".into(),
            channel_id: "channel-1".into(),
            title: "Export".into(),
            conditions: vec![
                LaunchCondition::AgentMerged {
                    agent_id: agent.id.clone(),
                    label: "SHOP-1".into(),
                    merge_requests: vec!["https://github.test/team/shop/pull/4".into()],
                },
                LaunchCondition::MergeRequestMerged {
                    url: "https://github.test/team/shop/pull/4".into(),
                },
                LaunchCondition::Date {
                    at: "2026-01-05T09:00:00.000Z".into(),
                },
                LaunchCondition::Check {
                    about: "la relecture du document".into(),
                    script: "atlas.tell('relu')".into(),
                    next_at: Some("2026-01-05T09:00:00.000Z".into()),
                    failures: 1,
                },
            ],
            problem: Some("Fermée sans être mergée".into()),
            created_at: "2026-01-01T10:00:00.000Z".into(),
        };
        let activity = ThreadActivity {
            channel_id: Some("channel-1".into()),
            is_busy: true,
            queued_message_ids: vec!["message-2".into()],
            stoppable_run_id: Some("run-1".into()),
        };
        let settings: Vec<SettingView> = [
            SettingScope::Everywhere,
            SettingScope::Project { name: "shop".into() },
            SettingScope::Channel { id: "channel-1".into() },
        ]
        .into_iter()
        .map(|scope| SettingView {
            key: "tone.style".into(),
            value: "direct".into(),
            scope,
        })
        .collect();
        let task = TaskView {
            id: "task-1".into(),
            title: "Index de recherche".into(),
            summary: "Chaque recherche relit toute la liste.".into(),
            sections: vec![StepField {
                name: "Ce que je propose".into(),
                text: "Ajouter un index.".into(),
            }],
            state: TaskState::Waiting,
            project: Some("shop".into()),
            channel_id: Some("channel-1".into()),
            origins: vec![TaskOrigin {
                author: TaskAuthor::External,
                label: Some("SHOP-12".into()),
                url: Some("https://example.com/SHOP-12".into()),
            }],
            kind: TaskKind::Change,
            rank: 2,
            is_sorted: true,
            is_outdated: true,
            reason: Some("La lenteur se voit à peine.".into()),
            conditions: vec![LaunchCondition::Date {
                at: "2026-01-05T09:00:00.000Z".into(),
            }],
            priority: TaskPriority::High,
            priority_reason: Some("Le catalogue double.".into()),
            missing: Some("Quel champ faut-il indexer ?".into()),
            comments: vec![TaskComment {
                id: "comment-1".into(),
                role: MessageRole::User,
                text: "Sur quelle table ?".into(),
                created_at: "2026-01-01T11:00:00.000Z".into(),
            }],
            is_answering: true,
            digest: Some(DigestState::Awaited),
            created_at: "2026-01-01T10:00:00.000Z".into(),
            updated_at: "2026-01-01T11:00:00.000Z".into(),
        };
        let habits = vec![HabitView {
            id: "habit-1".into(),
            text: "Le matin, dis-moi par quoi commencer.".into(),
            state: HabitState::On,
            when: Some("Chaque jour à 9 h".into()),
            action: Some("Un point sur ce qui attend".into()),
            exception: Some("Le vendredi".into()),
            project: Some("shop".into()),
            problem: Some("Quel moment du matin ?".into()),
            next_at: Some("2026-01-02T08:00:00.000Z".into()),
            script: Some("import atlas".into()),
            last_run_at: Some("2026-01-01T08:00:00.000Z".into()),
            point: Some(PointView {
                kind: DayPoint::Morning,
                time: "09:00".into(),
                days: vec![1, 2],
            }),
        }];
        let deliveries = vec![DeliveryView {
            agent_id: "agent-1".into(),
            url: "https://github.com/cairn/shop/pull/12".into(),
            head_sha: Some("abc123".into()),
            title: "feat: export".into(),
            project: "cairn/shop".into(),
            channel_id: Some("channel-1".into()),
            state: MergeRequestState::Open,
            pipeline: PipelineState::Success,
            kind: DeliveryKind::Feature,
            risk: Some(RiskLevel::VeryLow),
            reasons: vec!["change la configuration".into()],
            added: 17,
            removed: 1,
            blocker: Some("pipeline en cours".into()),
            approval: Some(DeliveryApproval::Suggested),
            is_approved_on_forge: true,
            is_environment_open: true,
            assigned: Some(AssignedView {
                author: "jane".into(),
                review: ReviewProgress::UpToDate,
                verdict: Some(Verdict::RequestChanges),
                is_published: true,
            }),
            target_branch: Some("main".into()),
            has_conflicts: true,
            has_feedback: true,
            findings_state: FindingsState::Fixable,
            merge_options: MergeOptions {
                deletes_branch: true,
                squashes: false,
            },
            approvers: vec![ApproverView {
                login: "john".into(),
                is_viewer: true,
                is_on_head: true,
            }],
            awaiting: Some(AwaitingState::Waiting),
            discussion: Some(DiscussionMark {
                channel_id: "channel-2".into(),
                answered_at: Some("2026-01-01T10:00:00.000Z".into()),
            }),
        }];
        let approval_record = ApprovalRecord {
            agreed: 11,
            disagreed: 1,
        };
        let delivery_detail = DeliveryDetail {
            sections: vec![DeliverySection {
                title: "Tests".into(),
                text: "12 passent".into(),
                is_main: true,
            }],
            findings: Some(vec![FindingView {
                severity: Some(FindingSeverity::High),
                category: Some("Data Integrity".into()),
                path: Some("src/export.rs".into()),
                line: Some(12),
                title: "Le fichier perd une ligne".into(),
                text: "Avec plus de mille factures.".into(),
            }]),
            risk_note: Some("Un seul écran change.".into()),
            captures: vec![CaptureView {
                screen: "Factures".into(),
                before: Some(PictureView {
                    caption: "Aucun export".into(),
                    path: "/home/.atlas/agents/agent-1/captures/before.png".into(),
                }),
                after: Some(PictureView {
                    caption: "Un bouton".into(),
                    path: "/home/.atlas/agents/agent-1/captures/after.png".into(),
                }),
            }],
            environment: Some(EnvironmentView::Online {
                url: "https://preview.example.com".into(),
            }),
            files: vec![FileChange {
                path: "src/export.rs".into(),
                previous_path: Some("src/csv.rs".into()),
                status: FileStatus::Changed,
                added: 2,
                removed: 1,
                patch: Some("@@ -1 +1,2 @@".into()),
                is_test: true,
            }],
        };
        let window = |used_percent, limit_percent| QuotaWindow {
            used_percent,
            limit_percent,
            resets_at: "2026-01-01T13:10:00.000Z".into(),
        };
        let quota = QuotaView {
            five_hour: Some(window(42, 80)),
            week: Some(window(31, 50)),
        };
        let snapshot = Snapshot {
            language: Language::Fr,
            bricks: vec![BrickSummary {
                id: "review".into(),
                name: "Review".into(),
                description: "Relit le travail.".into(),
                effort: Some(Effort::High),
                cache_ttl: Some(CacheTtl::FiveMinutes),
                is_disabled: false,
                is_watch: false,
                max_passes: Some(3),
                fixed_by: vec!["correction".into()],
            }],
            projects: vec![ProjectSummary {
                name: "shop".into(),
                path: "/repos/shop".into(),
            }],
            agents: vec![agent.clone()],
            channels: vec![channel.clone()],
            archived_channel_count: 12,
            messages: vec![message.clone(), plain],
            cards: vec![card.clone()],
            activities: vec![activity.clone()],
            tasks: vec![task.clone()],
            habits: habits.clone(),
            quota: quota.clone(),
            deliveries: deliveries.clone(),
            approval_record: approval_record.clone(),
            onboarding: OnboardingStep::Tone,
            settings: settings.clone(),
            is_keeping_awake: true,
        };
        let mut planning_record = review_agent();
        if let Some(step) = planning_record
            .steps
            .iter_mut()
            .find(|step| step.state == StepState::Current)
        {
            step.output = Some(StepOutput::from([("plan".to_owned(), "## Approche".to_owned())]));
            step.submitted_at = Some("2026-01-01T11:00:00.000Z".into());
            step.submissions = 2;
        }
        let planning = to_agent_view(&planning_record, &catalogue);
        let usage_totals = UsageTotals {
            tokens: StepUsage {
                input_tokens: 1,
                output_tokens: 2,
                cache_read_tokens: 3,
                cache_write_tokens: 4,
            },
            active_ms: 60_000,
            wait_ms: 1_000,
            agent_count: 1,
        };
        let sample = json!({
            "health": DaemonHealth { name: DAEMON_NAME, version: "0.1.0" },
            "names": {
                "language": names_of::<Language>(),
                "agentStatus": names_of::<AgentStatus>(),
                "stepState": names_of::<StepState>(),
                "forge": names_of::<Forge>(),
                "mergeRequestState": names_of::<MergeRequestState>(),
                "pipelineState": names_of::<PipelineState>(),
                "messageKind": names_of::<MessageKind>(),
                "messageTopic": names_of::<MessageTopic>(),
                "messageRole": names_of::<MessageRole>(),
                "catalogueDecision": names_of::<CatalogueDecision>(),
                "toolId": names_of::<ToolId>(),
                "toolState": names_of::<ToolState>(),
                "channelState": names_of::<ChannelState>(),
                "cardKind": names_of::<CardKind>(),
                "cardState": names_of::<CardState>(),
                "decisionAuthor": names_of::<DecisionAuthor>(),
                "onboardingStep": names_of::<OnboardingStep>(),
                "taskState": names_of::<TaskState>(),
                "taskKind": names_of::<TaskKind>(),
                "dayPoint": names_of::<DayPoint>(),
                "taskAuthor": names_of::<TaskAuthor>(),
                "taskPriority": names_of::<TaskPriority>(),
                "digestState": names_of::<DigestState>(),
                "habitState": names_of::<HabitState>(),
                "riskLevel": names_of::<RiskLevel>(),
                "deliveryKind": names_of::<DeliveryKind>(),
                "deliveryApproval": names_of::<DeliveryApproval>(),
                "reviewProgress": names_of::<ReviewProgress>(),
                "findingsState": names_of::<FindingsState>(),
                "findingSeverity": names_of::<FindingSeverity>(),
                "jobState": names_of::<JobState>(),
                "fileStatus": names_of::<FileStatus>(),
                "awaitingState": names_of::<AwaitingState>(),
            },
            "thread": ThreadView {
                channel_id: Some("channel-1".into()),
                messages: vec![message.clone()],
                cards: vec![card.clone()],
                agents: vec![agent.clone()],
                decisions: vec![decision.clone()],
                launches: vec![launch.clone()],
                has_more: true,
            },
            "messageSenders": [
                MessageSender::MainThread,
                MessageSender::Channel { title: "Panier".into() },
                MessageSender::Task { title: "Export".into() },
                MessageSender::Discussion { title: "feat: export".into() },
            ],
            "deliveryDiscussion": DiscussionView { channel_id: "discussion-1".into() },
            "deliveryDetail": delivery_detail,
            "deliveryJobs": [JobView {
                name: "lint".into(),
                stage: Some("test".into()),
                state: JobState::Failed,
                is_optional: true,
                url: Some("https://gitlab.com/cairn/shop/-/jobs/1".into()),
                started_at: Some("2026-01-01T10:00:00.000Z".into()),
                ended_at: Some("2026-01-01T10:02:00.000Z".into()),
            }],
            "deliveryFile": FileText { text: "fn main() {}".into() },
            "deliveryTriage": TriageView {
                author: "jane".into(),
                people: vec![PersonView { login: "john".into(), name: Some("John Doe".into()) }],
                labels: vec![LabelView { name: "bug".into(), color: "d9534f".into() }],
                assignees: vec!["jane".into()],
                reviewers: vec!["john".into()],
                chosen_labels: vec!["bug".into()],
                branches: vec!["main".into(), "release".into()],
                target: "main".into(),
                viewer: Some("jane".into()),
            },
            "deliveryThreads": [ReviewThreadView {
                id: "thread-1".into(),
                url: "https://gitlab.com/cairn/shop/-/merge_requests/1#note_1".into(),
                path: Some("src/export.rs".into()),
                line: Some(4),
                comments: vec![ReviewCommentView {
                    author: "john".into(),
                    is_viewer: true,
                    text: "Pourquoi ici ?".into(),
                    created_at: Some("2026-01-01T10:00:00.000Z".into()),
                }],
            }],
            "deliveryPictures": FilePictures { before: Some("iVA=".into()), after: Some("iVA=".into()) },
            "localEnvironment": EnvironmentView::Local,
            "environmentAddress": EnvironmentAddress { url: "http://localhost:4000".into() },
            "channelDeletion": ChannelDeletionView {
                refusal: Some("Un agent travaille".into()),
                dependents: vec!["Export".into()],
            },
            "tools": [ToolView { id: ToolId::Claude, state: ToolState::Ready, detail: Some("2.1.0".into()) }],
            "jira": [JiraView {
                site: "https://example.atlassian.net".into(),
                account: "Jane Doe".into(),
                problem: Some("Jira refuse le jeton".into()),
            }],
            "forges": [ForgeAccountView {
                forge: Forge::Gitlab,
                host: "gitlab.example.com".into(),
                account: "jane".into(),
                problem: Some("gitlab.example.com refuse le jeton".into()),
            }],
            "archivedWorkflows": [ArchivedWorkflowView {
                id: agent.id.clone(),
                ticket_ref: agent.ticket_ref.clone(),
                title: agent.title.clone(),
                repo_name: agent.repo_name.clone(),
                branch: agent.branch.clone(),
                archived_at: "2026-01-02T09:00:00.000Z".into(),
            }],
            "projects": [
                ProjectView {
                    name: "shop".into(),
                    path: "/repos/shop".into(),
                    remote_url: Some("git@forge.test:team/shop.git".into()),
                    base_branch: Some("develop".into()),
                    agent_count: 2,
                    notes: vec!["host".into()],
                },
                ProjectView {
                    name: "libre".into(),
                    path: "/repos/libre".into(),
                    remote_url: None,
                    base_branch: None,
                    agent_count: 0,
                    notes: Vec::new(),
                },
            ],
            "serverEvents": [
                ServerEvent::Snapshot { snapshot: Box::new(snapshot) },
                ServerEvent::Agent { agent: Box::new(agent.clone()) },
                ServerEvent::Agent { agent: Box::new(planning) },
                ServerEvent::Archived { agent_id: agent.id.clone() },
                ServerEvent::Message { message: Box::new(message) },
                ServerEvent::Activity { activity },
                ServerEvent::Channel { channel: Box::new(channel), archived_count: 12 },
                ServerEvent::ChannelRemoved { channel_id: "channel-1".into(), archived_count: 11 },
                ServerEvent::Card { card: Box::new(card) },
                ServerEvent::Notes {
                    channel_id: "channel-1".into(),
                    decisions: vec![decision],
                    launches: vec![launch],
                },
                ServerEvent::Task { task: Box::new(task) },
                ServerEvent::Habits { habits },
                ServerEvent::Quota { quota },
                ServerEvent::Deliveries { deliveries, approval_record },
                ServerEvent::Settings { settings },
                ServerEvent::Onboarding { step: OnboardingStep::Done },
                ServerEvent::MessagesRemoved { message_ids: vec!["message-2".into()] },
                ServerEvent::KeepingAwake { is_keeping_awake: true },
                ServerEvent::Reset,
            ],
            "usage": [
                UsageReport {
                    since: Some("2026-01-01T00:00:00.000Z".into()),
                    totals: usage_totals.clone(),
                    days: vec![UsageLine { key: "2026-01-01".into(), label: "2026-01-01".into(), totals: usage_totals }],
                    models: vec![],
                    projects: vec![],
                    bricks: vec![],
                    top_agents: vec![UsageAgent {
                        id: agent.id.clone(),
                        ticket_ref: "SHOP-1".into(),
                        title: "Panier".into(),
                        repo_name: "shop".into(),
                        is_archived: true,
                        tokens: StepUsage { input_tokens: 1, output_tokens: 2, cache_read_tokens: 3, cache_write_tokens: 4 },
                        active_ms: 60_000,
                        wait_ms: 1_000,
                    }],
                    orchestrator: UsageOrchestrator::default(),
                    steps_without_usage: 1,
                },
                UsageReport::default(),
            ],
            "terminalEvents": [
                TerminalServerEvent::Output { data: "bonjour".into() },
                TerminalServerEvent::Exit { code: Some(0) },
                TerminalServerEvent::Exit { code: None },
            ],
        });
        let generated = serde_json::to_string_pretty(&sample).expect("json") + "\n";
        for variants in [
            variants_of::<ServerEvent>(),
            variants_of::<TerminalServerEvent>(),
            variants_of::<MessageAction>(),
            variants_of::<CatalogueChange>(),
        ] {
            for variant in variants {
                assert!(
                    generated.contains(&format!("\"type\": \"{variant}\"")),
                    "the sample holds no {variant}"
                );
            }
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("contract-sample.json");
        if std::env::var_os("ATLAS_UPDATE_CONTRACT_SAMPLE").is_some() {
            std::fs::write(&path, &generated).expect("write");
        }
        let published = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            published == generated,
            "{} is not what the daemon serializes: rerun with ATLAS_UPDATE_CONTRACT_SAMPLE=1",
            path.display()
        );
    }

    /// The names an enum takes on the wire, read from its type: none can be forgotten here.
    fn names_of<T: ts_rs::TS>() -> Vec<String> {
        T::inline(&ts_rs::Config::new())
            .split(" | ")
            .map(|name| name.trim_matches('"').to_owned())
            .collect()
    }

    /// The variants of an enum sent with a `type`, read from its type too. One that holds another
    /// such enum names the variants of both.
    fn variants_of<T: ts_rs::TS>() -> Vec<String> {
        T::inline(&ts_rs::Config::new())
            .split("\"type\": \"")
            .skip(1)
            .filter_map(|rest| Some(rest.split_once('"')?.0.to_owned()))
            .collect()
    }
}
