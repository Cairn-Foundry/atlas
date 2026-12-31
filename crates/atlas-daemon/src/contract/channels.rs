// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the channels: one per subject, its thread, its cards, what was decided
//! in it and what waits in it.

use serde::{Deserialize, Serialize};

use super::{AgentView, ChatMessage, MergeRequestState, SettingInput, StepField};

/// The names of an enum kept in the registry as text, the same on the wire.
macro_rules! named {
    ($type:ty { $($variant:ident => $name:literal),+ $(,)? }) => {
        impl $type {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }

            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $($name => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}
pub(super) use named;

/// Where a channel stands, worked out from its cards and its agents, never told by a model.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChannelState {
    /// Nothing under way.
    Quiet,
    /// An agent is at work.
    Working,
    /// A question, or a permission, waits for the master.
    Question,
    /// A plan waits for the master.
    Plan,
    /// An agent is stopped by something it cannot remove.
    Blocked,
    /// A launch waits for its conditions.
    Planned,
    /// A report waits for what the master makes of it.
    Report,
    /// The work is done and waits for the review of the master.
    Ready,
    /// The merge request of someone else has the answer of the master: its author goes on.
    Answered,
    /// The work is done and leaves nothing to review.
    Done,
    /// Every merge request is merged.
    Merged,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelView {
    pub id: String,
    pub title: String,
    /// Whether its name is being drawn from what the master just wrote.
    pub is_naming: bool,
    /// Name of its project, none for a subject that has none yet.
    pub project: Option<String>,
    /// Reference of its ticket or epic, when there is one.
    pub ticket_ref: Option<String>,
    /// What it is about and where it stands, in one or two sentences.
    pub summary: Option<String>,
    /// Where the subject comes from when it is not the master: the name of the tracker or forge.
    pub origin: Option<String>,
    pub state: ChannelState,
    /// What the state is about, in a few words: a launch says what it waits for.
    pub state_detail: Option<String>,
    /// Cards that wait for the master.
    pub waiting_count: u32,
    /// Agents whose work is not over.
    pub agent_count: u32,
    pub active_at: String,
    /// ISO date it was archived, none while it is open.
    pub archived_at: Option<String>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CardKind {
    Question,
    Plan,
    /// The workflow of an agent, drawn from the agent itself.
    Progress,
    Result,
    Block,
    Exploration,
    /// A sensitive action an agent or the main session asks to run.
    Confirmation,
    /// A setting that would widen what Atlas may do alone.
    Setting,
    /// A text written for the master to use elsewhere, copied in one click.
    Content,
    /// What an audit or an analysis found, drawn as a board, which waits for what he makes of it.
    Report,
}

named!(CardKind {
    Content => "content",
    Report => "report",
    Question => "question",
    Plan => "plan",
    Progress => "progress",
    Result => "result",
    Block => "block",
    Exploration => "exploration",
    Confirmation => "confirmation",
    Setting => "setting",
});

impl CardKind {
    /// Whether an open card of this kind waits for the master.
    pub fn is_awaiting(self) -> bool {
        matches!(
            self,
            Self::Question | Self::Plan | Self::Block | Self::Confirmation | Self::Setting | Self::Report
        )
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CardState {
    Open,
    /// The master answered it.
    Answered,
    /// It is no longer up to date: the work went on without an answer.
    Closed,
}

named!(CardState { Open => "open", Answered => "answered", Closed => "closed" });

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardOption {
    pub label: String,
    #[serde(default)]
    pub detail: Option<String>,
    /// The option its author advises.
    #[serde(default)]
    pub is_advised: bool,
}

/// How a part of a report stands.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReportLevel {
    Good,
    /// To keep an eye on, or to improve.
    Watch,
    Problem,
    /// A fact, neither good nor bad.
    #[default]
    Neutral,
}

/// A figure worth reading at a glance: `12` `routes without a test`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportFigure {
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub level: ReportLevel,
}

/// One subject of a report.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportTopic {
    pub title: String,
    #[serde(default)]
    pub level: ReportLevel,
    /// What was found, in one or two sentences.
    pub text: String,
    /// What to do about it, in one sentence.
    #[serde(default)]
    pub action: Option<String>,
}

/// The board of a report; its conclusion is the body of the card, the choices it leaves its options.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReportBoard {
    pub level: ReportLevel,
    pub figures: Vec<ReportFigure>,
    pub topics: Vec<ReportTopic>,
    /// The whole report, in Markdown.
    pub text: Option<String>,
}

/// What a card says; what changes with its life is beside it, in `CardView`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CardContent {
    pub title: String,
    /// Markdown: the context of a question, the reason of a block, the conclusion of an exploration.
    /// The very text to copy for a content.
    pub body: Option<String>,
    /// The language of a content that is code, none for prose.
    pub language: Option<String>,
    pub options: Vec<CardOption>,
    /// What its author advises, and why, in one sentence.
    pub advice: Option<String>,
    /// The parts of a plan or of a result.
    pub sections: Vec<StepField>,
    /// Replies to offer, three at most.
    pub suggestions: Vec<String>,
    /// The command or the tool a confirmation is about.
    pub command: Option<String>,
    /// The step and the version of a plan, which its decision names.
    pub step_id: Option<String>,
    pub version: Option<u32>,
    pub merge_requests: Vec<String>,
    /// What a setting card changes once accepted.
    pub setting: Option<SettingInput>,
    /// The launch a confirmation holds.
    pub launch_id: Option<String>,
    /// What a report found.
    pub board: Option<ReportBoard>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardView {
    pub id: String,
    /// None for a card of the main thread.
    pub channel_id: Option<String>,
    pub agent_id: Option<String>,
    pub kind: CardKind,
    pub state: CardState,
    pub content: CardContent,
    /// What the master answered.
    pub answer: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Body of `POST /api/cards/:id/answer`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum CardAnswerInput {
    /// Words of the master, or the label of the option he picked.
    Reply { text: String },
    /// Approves a plan, allows an action, accepts a setting.
    Approve,
    /// Refuses an action or a setting.
    Refuse,
    /// Allows an action, and the ones of its kind from now on, in this project.
    ApproveAlways,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionAuthor {
    Master,
    Agent,
    Orchestrator,
}

named!(DecisionAuthor { Master => "master", Agent => "agent", Orchestrator => "orchestrator" });

/// A choice made in a channel, by the master or for him.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionView {
    pub id: String,
    pub channel_id: String,
    pub agent_id: Option<String>,
    pub author: DecisionAuthor,
    pub subject: String,
    pub choice: String,
    pub reason: Option<String>,
    /// What the master said to do instead, once he corrected it.
    pub correction: Option<String>,
    pub created_at: String,
}

/// What must be true before a launch starts. The merge request is followed by its link, so the
/// condition outlives the agent that opened it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum LaunchCondition {
    /// The work of another agent is merged. Its links are found once it has opened them.
    #[serde(rename_all = "camelCase")]
    AgentMerged {
        agent_id: String,
        label: String,
        #[serde(default)]
        merge_requests: Vec<String>,
    },
    MergeRequestMerged {
        url: String,
    },
    /// From an ISO date on.
    Date {
        at: String,
    },
    /// Until a script of Atlas has something to tell.
    #[serde(rename_all = "camelCase")]
    Check {
        /// What it looks for, as the master reads it.
        about: String,
        script: String,
        #[serde(default)]
        next_at: Option<String>,
        /// How many of its runs failed in a row.
        #[serde(default)]
        failures: u8,
    },
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedLaunchView {
    pub id: String,
    pub channel_id: String,
    pub title: String,
    pub conditions: Vec<LaunchCondition>,
    /// Why it cannot start by itself any more, none while it can.
    pub problem: Option<String>,
    pub created_at: String,
}

/// One page of a thread, oldest message first. The main thread has no channel.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadView {
    pub channel_id: Option<String>,
    pub messages: Vec<ChatMessage>,
    /// The cards its messages show.
    pub cards: Vec<CardView>,
    /// The agents of the channel, those taken off the board included.
    pub agents: Vec<AgentView>,
    pub decisions: Vec<DecisionView>,
    pub launches: Vec<PlannedLaunchView>,
    /// Whether older messages are left to load, before the first one of the page.
    pub has_more: bool,
}

/// What the session of a thread is doing; the main thread has no channel.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadActivity {
    pub channel_id: Option<String>,
    pub is_busy: bool,
    /// The messages of the master whose run has not started, in the order they will run.
    pub queued_message_ids: Vec<String>,
    /// The run the master may stop.
    pub stoppable_run_id: Option<String>,
}

/// Body of `POST /api/channels`: the master opens a channel.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CreateChannelInput {
    /// None leaves its name to the discussion.
    pub title: Option<String>,
    pub project: Option<String>,
}

/// Body of `POST /api/channels/:id/title`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChannelTitleInput {
    pub title: String,
}

/// What deleting a channel would lose, shown before the master confirms it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelDeletionView {
    /// Why it is refused, none when it can be deleted.
    pub refusal: Option<String>,
    /// Titles of the launches of other channels that wait for this one.
    pub dependents: Vec<String>,
}

/// Whether a state leaves code out of the target branch.
pub fn is_unmerged(state: Option<MergeRequestState>) -> bool {
    !matches!(state, Some(MergeRequestState::Merged | MergeRequestState::Closed))
}
