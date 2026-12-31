// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the messages: their cards, their buttons and what a client posts.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::{Issue, StepState};
use crate::language::tr;

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MessageKind {
    Text,
    /// The orchestrator launched an agent with this workflow.
    Launch,
    /// The orchestrator validated or sent back a step.
    Decision,
    /// The upcoming steps of an agent changed.
    Workflow,
    /// An agent opened merge requests, or was given one to work on: the card follows them live.
    MergeRequest,
    /// An agent waits for the master's answer in its terminal.
    Question,
    /// An agent cannot move forward alone.
    Blocked,
    /// A plan waits for the master's validation.
    Plan,
    /// A loop stopped: the master says what comes next.
    Hold,
    SessionFailed,
    /// An agent needs a repository that is not a declared project.
    RepoUndeclared,
    /// An agent proposes a note for the memory of the projects.
    Note,
    /// The orchestrator proposes a change of the catalogue.
    Catalogue,
    /// An agent reached the end of its workflow.
    Delivered,
    InstallFailed,
    OrchestratorError,
    CatalogueRejected,
    /// What became of a message the master broadcast.
    Broadcast,
    /// The message shows the card `card_id` names.
    Card,
    /// One line on what was just done, such as a message handed to a channel, that can be undone.
    Notice,
}

impl MessageKind {
    pub(crate) const ALL: [Self; 20] = [
        Self::Text,
        Self::Launch,
        Self::Decision,
        Self::Workflow,
        Self::MergeRequest,
        Self::Question,
        Self::Blocked,
        Self::Plan,
        Self::Hold,
        Self::SessionFailed,
        Self::RepoUndeclared,
        Self::Note,
        Self::Catalogue,
        Self::Delivered,
        Self::InstallFailed,
        Self::OrchestratorError,
        Self::CatalogueRejected,
        Self::Broadcast,
        Self::Card,
        Self::Notice,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Launch => "launch",
            Self::Decision => "decision",
            Self::Workflow => "workflow",
            Self::MergeRequest => "merge-request",
            Self::Question => "question",
            Self::Blocked => "blocked",
            Self::Plan => "plan",
            Self::Hold => "hold",
            Self::SessionFailed => "session-failed",
            Self::RepoUndeclared => "repo-undeclared",
            Self::Note => "note",
            Self::Catalogue => "catalogue",
            Self::Delivered => "delivered",
            Self::InstallFailed => "install-failed",
            Self::OrchestratorError => "orchestrator-error",
            Self::CatalogueRejected => "catalogue-rejected",
            Self::Broadcast => "broadcast",
            Self::Card => "card",
            Self::Notice => "notice",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardStep {
    pub name: String,
    pub state: StepState,
}

/// What a card shows besides the text of its message.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageCard {
    /// The ticket of the agent the card is about, null when it is about none.
    pub ticket_ref: Option<String>,
    pub steps: Vec<CardStep>,
    /// Links of the merge requests a merge request card follows, or a delivery opened.
    #[serde(default)]
    pub merge_requests: Vec<String>,
    /// The part of the card that changes from one message to the next: a reason, an error, the name
    /// of a repository. The sentences around it are the client's.
    #[serde(default)]
    pub detail: Option<String>,
    /// What a work that opened no merge request leaves the master to read, in Markdown.
    #[serde(default)]
    pub report: Option<String>,
}

/// A change to the master's catalogue in `~/.atlas`, proposed by the orchestrator and applied only
/// once the master validates it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum CatalogueChange {
    /// Writes `bricks/<id>.yml`: a new brick, or a new version of one.
    Brick { id: String, content: String },
    /// Writes the folder `skills/<name>/`, whole: each file by its path in the folder.
    Skill {
        name: String,
        files: IndexMap<String, String>,
    },
    /// Writes `subagents/<name>.md`.
    Subagent { name: String, content: String },
    /// Takes a brick out of service; a brick is never deleted.
    Disable { id: String },
    /// Puts a disabled brick back in service.
    Enable { id: String },
}

/// What the master made of a change to the catalogue the orchestrator proposed.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogueDecision {
    Applied,
    Refused,
}

/// Body of `POST /api/messages/:id/catalogue-change`: the master's decision on the change the message proposes.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogueDecisionInput {
    pub decision: CatalogueDecision,
}

/// What the master can do straight from a message: the buttons under it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum MessageAction {
    /// Open the agent's session view.
    Session,
    /// Open a page elsewhere, such as the merge request.
    Link { label: String, url: String },
    /// Reopen the agent's closed session.
    Resume,
    /// Take the agent off the board.
    Archive,
    /// Keep `note` in the memory of the project `repo`, or of every project when `repo` is none.
    SaveNote { repo: Option<String>, note: String },
    /// Apply or refuse a change to the catalogue the orchestrator proposed; `decision` is set once
    /// the master made it, and the message keeps it.
    ApplyCatalogueChange {
        change: CatalogueChange,
        #[serde(default)]
        decision: Option<CatalogueDecision>,
    },
    /// Open a channel.
    #[serde(rename_all = "camelCase")]
    Channel { channel_id: String },
    /// Open the tasks.
    Tasks,
    /// Open the habits.
    Habits,
    /// Open the deliveries.
    Deliveries,
    /// Take back what the message tells; the message keeps it once it is.
    #[serde(rename_all = "camelCase")]
    Undo { target: UndoTarget, is_undone: bool },
}

/// What an undo takes back.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum UndoTarget {
    /// A message handed to a channel: `message_id` is the one posted there.
    Route { message_id: String },
    /// A channel archived.
    Archive { channel_id: String },
    /// A setting changed.
    Setting { change_id: String },
    /// A habit written down.
    Habit { habit_id: String },
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    User,
    Assistant,
}

impl MessageRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

/// Who hands a request to a thread in place of the master.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MessageSender {
    MainThread,
    /// The session of another channel.
    Channel {
        title: String,
    },
    /// A task that starts.
    Task {
        title: String,
    },
    /// The discussion of a merge request.
    Discussion {
        title: String,
    },
}

impl MessageSender {
    /// As a session reads it before the words.
    pub fn describe(&self) -> String {
        match self {
            Self::MainThread => "Main thread, for the master".to_owned(),
            Self::Channel { title } => format!("Channel {title}"),
            Self::Task { title } => format!("Task {title}"),
            Self::Discussion { title } => format!("Discussion of the merge request {title}, for the master"),
        }
    }
}

/// What a notice tells was done, which the client draws before its words.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MessageTopic {
    /// Words handed to another conversation.
    Handover,
    Archive,
    Habit,
    Merge,
    Review,
    Setting,
    /// A work Atlas started by itself.
    Start,
    Ticket,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: MessageRole,
    /// Set on a request, whose role is `user`, that the master did not write himself.
    pub sender: Option<MessageSender>,
    pub kind: MessageKind,
    /// None on what is no notice, and on those of an earlier version.
    pub topic: Option<MessageTopic>,
    /// The message itself; for a card, the reason the orchestrator gave.
    pub text: String,
    pub card: Option<MessageCard>,
    /// Buttons to offer under the message, in order; they act on `agent_id`.
    pub actions: Vec<MessageAction>,
    pub agent_id: Option<String>,
    /// The channel it was posted in, none for the main thread.
    pub channel_id: Option<String>,
    /// The card it shows.
    pub card_id: Option<String>,
    /// Replies to offer the master, three at most.
    pub suggestions: Vec<String>,
    pub created_at: String,
}

/// What a client posts on `POST /api/messages`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PostMessageInput {
    pub text: String,
    #[serde(default)]
    pub broadcast: bool,
    /// Ids of the agents mentioned with @ in the message; the orchestrator gets their context.
    #[serde(default)]
    pub mentions: Vec<String>,
    /// Names of the projects mentioned with @ in the message.
    #[serde(default)]
    pub projects: Vec<String>,
    /// The channel it is written in, none for the main thread.
    #[serde(default, rename = "channelId")]
    pub channel_id: Option<String>,
}

const MAX_MENTIONS: usize = 20;
pub(super) const MAX_PROJECT_MENTIONS: usize = 20;

impl PostMessageInput {
    pub fn validated(mut self) -> Result<Self, Vec<Issue>> {
        self.text = self.text.trim().to_owned();
        let mut issues = Vec::new();
        if self.text.is_empty() {
            issues.push(Issue::new("text", &tr!("texte vide", "empty text")));
        }
        if self.mentions.len() > MAX_MENTIONS || self.mentions.iter().any(String::is_empty) {
            issues.push(Issue::new(
                "mentions",
                &tr!(
                    "vingt agents au plus, identifiants non vides",
                    "twenty agents at most, non-empty ids"
                ),
            ));
        }
        if self.projects.len() > MAX_PROJECT_MENTIONS || self.projects.iter().any(String::is_empty) {
            issues.push(Issue::new(
                "projects",
                &tr!(
                    "vingt projets au plus, noms non vides",
                    "twenty projects at most, non-empty names"
                ),
            ));
        }
        if issues.is_empty() { Ok(self) } else { Err(issues) }
    }
}
