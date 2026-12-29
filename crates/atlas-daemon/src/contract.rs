// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The public contract of the daemon: what its HTTP API and WebSockets carry.
//!
//! These types are the only description of the contract. The tests write one of everything the
//! daemon sends as `contract-sample.json`, which the tests of the desktop client read in full.

use crate::brick::{CacheTtl, Effort};
use crate::language::tr;
use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};

pub use atlas_i18n::Language;
pub use atlas_link::DAEMON_NAME;

mod channels;
mod deliveries;
mod habits;
mod jira;
mod quota;
mod settings;
mod tasks;

pub use channels::*;
pub use deliveries::*;
pub use habits::*;
pub use jira::*;
pub use quota::*;
pub use settings::*;
pub use tasks::*;

use crate::text::to_camel_case;

pub const DAEMON_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Lines of history the daemon keeps for a session's terminal.
pub const TERMINAL_SCROLLBACK_LINES: usize = 5000;

/// Field of `complete_step` that holds a rendering for the master, in Markdown.
pub const REPORT_FIELD: &str = "report";

const NOTE_MAX_CHARS: usize = 300;
const SETUP_MAX_CHARS: usize = 500;

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    Working,
    Waiting,
    Blocked,
    Done,
}

impl AgentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Blocked => "blocked",
            Self::Done => "done",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Working, Self::Waiting, Self::Blocked, Self::Done]
            .into_iter()
            .find(|status| status.as_str() == value)
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    /// Planned, not started.
    Upcoming,
    Current,
    Done,
    /// Removed from the workflow before it started; kept so the board shows what was dropped.
    Skipped,
    /// Declared done outside Atlas when the agent was launched further down its workflow.
    External,
}

impl StepState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upcoming => "upcoming",
            Self::Current => "current",
            Self::Done => "done",
            Self::Skipped => "skipped",
            Self::External => "external",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Upcoming, Self::Current, Self::Done, Self::Skipped, Self::External]
            .into_iter()
            .find(|state| state.as_str() == value)
    }
}

/// Tokens a step consumed, read from the Claude Code transcripts of its sessions.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

impl std::ops::AddAssign for StepUsage {
    fn add_assign(&mut self, other: Self) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
    }
}

/// Tokens and time added up over some closed steps.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTotals {
    pub tokens: StepUsage,
    /// Milliseconds the steps worked, their wait for the master excluded.
    pub active_ms: u64,
    /// Milliseconds spent waiting for the master.
    pub wait_ms: u64,
    /// Distinct agents the steps belong to.
    pub agent_count: u64,
}

/// One line of a breakdown of the usage report.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLine {
    /// What the line is about: a day (`YYYY-MM-DD`), a model, a repository path or a brick id.
    pub key: String,
    pub label: String,
    pub totals: UsageTotals,
}

/// What one agent consumed over the period.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageAgent {
    pub id: String,
    pub ticket_ref: String,
    pub title: String,
    pub repo_name: String,
    pub is_archived: bool,
    pub tokens: StepUsage,
    pub active_ms: u64,
    pub wait_ms: u64,
}

/// What the orchestrator consumed over the period.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageOrchestrator {
    pub tokens: StepUsage,
    pub run_count: u64,
    /// Milliseconds its runs lasted: not part of the active time of the agents.
    pub duration_ms: u64,
}

/// What the factory consumed over a period. Only the closed steps of the agents count.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    /// Start of the period, none for all time.
    pub since: Option<String>,
    /// The orchestrator's tokens included.
    pub totals: UsageTotals,
    /// The days that have something to show, oldest first; the orchestrator's tokens included.
    pub days: Vec<UsageLine>,
    /// Most tokens first, as `projects` and `bricks`; the orchestrator's tokens included.
    pub models: Vec<UsageLine>,
    pub projects: Vec<UsageLine>,
    pub bricks: Vec<UsageLine>,
    /// The agents that consumed the most tokens, archived ones included.
    pub top_agents: Vec<UsageAgent>,
    pub orchestrator: UsageOrchestrator,
    /// Closed steps whose tokens could not be read: their time counts, their tokens do not.
    pub steps_without_usage: u64,
}

/// One step of an agent's own workflow: a brick of the catalogue, with what it cost.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStepView {
    pub id: String,
    pub brick_id: String,
    pub name: String,
    pub state: StepState,
    /// Review pass, 1 for anything that is not a repeated review.
    pub pass: u32,
    pub model: String,
    /// Reasoning effort the step's brick declares; none leaves it to the daemon's configuration.
    pub effort: Option<Effort>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    /// Milliseconds spent waiting for the master during the step.
    pub wait_ms: i64,
    pub usage: Option<StepUsage>,
    /// Tools called during the step, its subagents included; none until the step is closed.
    pub tool_calls: Option<u32>,
    /// Review steps: findings at the threshold reported by the pass.
    pub findings: Option<u32>,
    /// What the step delivered: the fields its brick asks of `complete_step`, in the brick's
    /// order. The report is left out, sent apart as the agent's report.
    pub delivered: Vec<StepField>,
}

/// One field a step handed over as it closed.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepField {
    pub name: String,
    /// Markdown, written by the agent.
    pub text: String,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReport {
    /// Name of the step that wrote it.
    pub step_name: String,
    pub markdown: String,
    pub written_at: String,
}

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

/// A forge Atlas reads merge requests from.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Forge {
    Github,
    Gitlab,
}

impl Forge {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitlab => "gitlab",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Github, Self::Gitlab]
            .into_iter()
            .find(|forge| forge.as_str() == value)
    }
}

/// Where a merge request stands on its forge.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeRequestState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl MergeRequestState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Draft => "draft",
            Self::Merged => "merged",
            Self::Closed => "closed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Open, Self::Draft, Self::Merged, Self::Closed]
            .into_iter()
            .find(|state| state.as_str() == value)
    }

    /// Merged or closed: nothing more happens on it.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Merged | Self::Closed)
    }
}

/// The checks of the last commit of a merge request, all of them taken together.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PipelineState {
    /// No pipeline for the last commit, or none yet.
    None,
    Running,
    Success,
    Failed,
    Canceled,
}

impl PipelineState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Running => "running",
            Self::Success => "success",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::None, Self::Running, Self::Success, Self::Failed, Self::Canceled]
            .into_iter()
            .find(|state| state.as_str() == value)
    }
}

/// A merge request of an agent, as the board shows it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeRequestView {
    pub url: String,
    /// None for a link of a forge Atlas does not read: it is only shown.
    pub forge: Option<Forge>,
    /// Path of the project on the forge, or the host of a forge Atlas does not read.
    pub project: String,
    pub number: Option<u64>,
    /// What the forge last said, none until Atlas has read it or for a forge it does not read.
    pub title: Option<String>,
    pub state: Option<MergeRequestState>,
    pub pipeline: Option<PipelineState>,
    /// Threads still open that wait for an answer: new ones, or answered ones someone wrote in since.
    pub pending_threads: u32,
    /// Threads still open that the agent answered, with nothing written since.
    pub answered_threads: u32,
    /// ISO date of the last reading, none before the first.
    pub checked_at: Option<String>,
    /// Why the last reading failed (forge tool missing, access refused), none when it worked.
    pub read_error: Option<String>,
}

/// A plan an agent handed to the master, waiting for his decision.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPlanView {
    pub step_id: String,
    pub step_name: String,
    /// 1 for the first submission of the step; a decision names the version it is about.
    pub version: u32,
    /// ISO date of the submission.
    pub submitted_at: String,
    /// The fields the step hands over, in the brick's order.
    pub fields: Vec<StepField>,
}

/// A whole workflow added up. Its measures are those of the closed steps, none when none has them.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSummary {
    pub tokens: Option<StepUsage>,
    /// Milliseconds the steps worked, their wait for the master excluded.
    pub active_ms: Option<u64>,
    /// Milliseconds spent waiting for the master.
    pub wait_ms: Option<u64>,
    pub tool_calls: Option<u64>,
    /// Steps done, those done outside Atlas included.
    pub done_step_count: u32,
    /// Every step but the skipped ones.
    pub step_count: u32,
    /// Closed passes of the loops of the workflow.
    pub loop_pass_count: u32,
}

/// A workflow taken off the board, as the list of the archives shows it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedWorkflowView {
    pub id: String,
    pub ticket_ref: String,
    pub title: String,
    /// Name of the project the agent worked in: the declared one, else the repository folder.
    pub repo_name: String,
    pub branch: String,
    /// ISO date of the archiving.
    pub archived_at: String,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentView {
    pub id: String,
    pub ticket_ref: String,
    pub title: String,
    /// Name of the project the agent works in: the declared one, else the repository folder.
    pub repo_name: String,
    pub repo_path: String,
    pub worktree_path: String,
    pub branch: String,
    /// Names of the other projects the agent also works in, each in a worktree on the same branch.
    pub extra_repos: Vec<String>,
    /// Brick of the current step.
    pub step_id: String,
    /// The agent's workflow, in order: what it went through, where it is, what remains.
    pub steps: Vec<AgentStepView>,
    pub summary: WorkflowSummary,
    pub status: AgentStatus,
    pub status_reason: Option<String>,
    /// ISO date the agent entered its current step.
    pub step_started_at: String,
    /// ISO date the agent started waiting, none when not waiting.
    pub waiting_since: Option<String>,
    /// Merge requests the agent opened or was given, one per repository, in the order they came.
    pub merge_requests: Vec<MergeRequestView>,
    /// Session currently attached to the agent's terminal, none when closed.
    pub live_session_id: Option<String>,
    /// Latest rendering written for the master, shown without reopening the session.
    pub report: Option<AgentReport>,
    /// The channel the agent works for, none once it was deleted.
    pub channel: Option<ChannelRef>,
    /// The plan waiting for the master's decision, none when no decision is awaited.
    pub pending_plan: Option<PendingPlanView>,
    pub created_at: String,
    pub updated_at: String,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub id: String,
    pub agent_id: String,
    /// Session group of the brick the session was opened for.
    pub group: String,
    pub model: String,
    /// Brick the session was opened for.
    pub step_id: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub outcome: Option<String>,
}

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

/// What the master decides about a plan.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum PlanDecision {
    Approve,
    /// Sends the plan back to its agent with what to change.
    RequestChanges {
        comment: String,
    },
}

/// Body of `POST /api/agents/:id/plan-decision`: the master's decision on the plan he read.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanDecisionInput {
    pub step_id: String,
    pub version: u32,
    pub decision: PlanDecision,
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

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: MessageRole,
    pub kind: MessageKind,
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
    /// Review and watch bricks: passes allowed before the master is asked.
    pub max_passes: Option<u32>,
    /// Review and watch bricks: the bricks that alternate with their passes, in order; empty for the others.
    pub fixed_by: Vec<String>,
}

/// A declared project, as the snapshot lists it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectSummary {
    pub name: String,
    pub path: String,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// The language the daemon speaks, which the page speaks too.
    pub language: Language,
    /// The catalogue, for the names of the steps.
    pub bricks: Vec<BrickSummary>,
    /// The declared projects, which the master can mention with @.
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
    /// True while `caffeinate` keeps the machine awake for the agents still in their workflow.
    pub is_keeping_awake: bool,
}

/// Body of `POST /api/bricks/:id/enabled`: the master puts a brick out of service or back in.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrickEnabledInput {
    pub is_enabled: bool,
}

/// Body of `POST /api/bricks/:id/cache-ttl`: the master picks the prompt cache TTL of a brick.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrickCacheTtlInput {
    pub cache_ttl: CacheTtl,
}

/// Body of `POST /api/language`: the language the master picks for the whole factory.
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
    /// Messages left the thread, withdrawn by the master.
    #[serde(rename = "messagesRemoved")]
    MessagesRemoved {
        #[serde(rename = "messageIds")]
        message_ids: Vec<String>,
    },
    /// `caffeinate` started or stopped keeping the machine awake.
    #[serde(rename = "keepingAwake")]
    KeepingAwake {
        #[serde(rename = "isKeepingAwake")]
        is_keeping_awake: bool,
    },
    /// The master started a new conversation: the client empties the chat thread.
    Reset,
}

/// Messages pushed on `GET /ws/terminal/:agentId`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TerminalServerEvent {
    Output { data: String },
    Exit { code: Option<i32> },
}

/// Messages the terminal of the page sends on `GET /ws/terminal/:agentId`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TerminalClientEvent {
    Input { data: String },
    Resize { cols: u16, rows: u16 },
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

/// A project Atlas can launch agents in.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoView {
    pub name: String,
    pub path: String,
    /// Ticket prefixes that belong to this project: `CAIRN` sends `CAIRN-123` here.
    pub ticket_prefixes: Vec<String>,
    /// Branch new work starts from, fetched from origin first; none means the branch checked out.
    pub base_branch: Option<String>,
    /// The project's memory: what the master taught an agent once and every later agent should know.
    pub notes: Vec<String>,
    /// Shell command that installs the dependencies, run in each worktree Atlas creates.
    pub setup: Option<String>,
}

/// A declared project, as the settings list it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub name: String,
    pub path: String,
    /// URL of the `origin` remote, without the credentials it may carry; none when there is none.
    pub remote_url: Option<String>,
    /// Branch new work starts from; none means the branch checked out.
    pub base_branch: Option<String>,
    /// Agents on the board that work in the project, as their main repository or another one.
    pub agent_count: u32,
    /// The project's memory: what the master taught an agent once and every later agent should know.
    pub notes: Vec<String>,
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

/// One line of a project's memory.
pub fn parse_repo_note(note: &str) -> Result<String, String> {
    single_line(note, NOTE_MAX_CHARS)
}

/// The command that installs a project's dependencies.
pub fn parse_repo_setup(setup: &str) -> Result<String, String> {
    single_line(setup, SETUP_MAX_CHARS)
}

pub fn is_brick_id(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|first| first.is_ascii_lowercase())
        && chars.all(|character| character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-')
}

fn is_ticket_prefix(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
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

/// Body of `POST /api/repos`: a folder the master picked.
#[derive(Debug, Clone, Deserialize)]
pub struct ProjectFolderInput {
    pub path: String,
}

/// A project as the master or the orchestrator declares it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoInput {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub ticket_prefixes: Vec<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    /// Notes to add to the project's memory; the ones it already holds are kept.
    #[serde(default)]
    pub notes: Vec<String>,
    /// Command that installs the dependencies in a new worktree; absent keeps the current one, null removes it.
    #[serde(default, deserialize_with = "present")]
    pub setup: Option<Option<String>>,
}

impl RepoInput {
    /// The input trimmed and checked, or what is wrong with it.
    pub fn validated(mut self) -> Result<Self, Vec<Issue>> {
        let mut issues = Vec::new();
        self.name = self.name.trim().to_owned();
        self.path = self.path.trim().to_owned();
        let is_name_valid = !self.name.is_empty()
            && self
                .name
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-'));
        if !is_name_valid {
            issues.push(Issue::new(
                "name",
                &tr!(
                    "nom : lettres, chiffres, point, tiret, souligné",
                    "name: letters, digits, dot, dash, underscore"
                ),
            ));
        }
        if self.path.is_empty() {
            issues.push(Issue::new("path", &tr!("chemin vide", "empty path")));
        }
        self.ticket_prefixes = self
            .ticket_prefixes
            .iter()
            .map(|prefix| prefix.trim().to_owned())
            .collect();
        if !self.ticket_prefixes.iter().all(|prefix| is_ticket_prefix(prefix)) {
            issues.push(Issue::new(
                "ticketPrefixes",
                &tr!(
                    "préfixe : une lettre puis lettres, chiffres ou souligné",
                    "prefix: a letter then letters, digits or underscore"
                ),
            ));
        }
        self.base_branch = self.base_branch.map(|branch| branch.trim().to_owned());
        if self.base_branch.as_deref() == Some("") {
            issues.push(Issue::new("baseBranch", &tr!("branche vide", "empty branch")));
        }
        let mut notes = Vec::new();
        for note in &self.notes {
            match parse_repo_note(note) {
                Ok(note) => notes.push(note),
                Err(reason) => issues.push(Issue::new("notes", reason)),
            }
        }
        self.notes = notes;
        if let Some(Some(setup)) = &self.setup {
            match parse_repo_setup(setup) {
                Ok(parsed) => self.setup = Some(Some(parsed)),
                Err(reason) => issues.push(Issue::new("setup", reason)),
            }
        }
        if issues.is_empty() { Ok(self) } else { Err(issues) }
    }
}

/// Longest model name a planned step takes.
const MODEL_MAX_CHARS: usize = 100;

/// A step the orchestrator plans: a brick, and the model and effort that replace the brick's.
/// Written as the brick id alone, or as an object.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawPlannedStep")]
pub struct PlannedStep {
    pub brick: String,
    pub model: Option<String>,
    pub effort: Option<Effort>,
}

impl From<String> for PlannedStep {
    fn from(brick: String) -> Self {
        Self {
            brick,
            model: None,
            effort: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged, expecting = "a step is a brick id, or an object {brick, model?, effort?}")]
enum RawPlannedStep {
    Id(String),
    Object(RawStepObject),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStepObject {
    brick: String,
    model: Option<String>,
    effort: Option<String>,
}

impl TryFrom<RawPlannedStep> for PlannedStep {
    type Error = String;

    fn try_from(raw: RawPlannedStep) -> Result<Self, String> {
        let object = match raw {
            RawPlannedStep::Id(brick) => return Ok(brick.into()),
            RawPlannedStep::Object(object) => object,
        };
        let model = object.model.map(|model| parse_model(&model)).transpose()?;
        let effort = object.effort.map(|effort| parse_effort(&effort)).transpose()?;
        Ok(Self {
            brick: object.brick,
            model,
            effort,
        })
    }
}

/// The model goes to the command line, through `cmd.exe` on Windows: only the characters of a
/// model name pass.
fn parse_model(value: &str) -> Result<String, String> {
    let model = value.trim();
    let is_valid = !model.is_empty()
        && model.len() <= MODEL_MAX_CHARS
        && model
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '[' | ']'));
    if !is_valid {
        return Err(tr!("model invalide : « {value} »", "invalid model: \"{value}\""));
    }
    Ok(model.to_owned())
}

fn parse_effort(value: &str) -> Result<Effort, String> {
    Effort::parse(value.trim()).ok_or_else(|| {
        tr!(
            "effort inconnu : « {value} » (low, medium, high, xhigh ou max)",
            "unknown effort: \"{value}\" (low, medium, high, xhigh or max)"
        )
    })
}

/// What launches an agent. Its main project is found from `repo_path`, else from the first name of
/// `repos`, else from the prefix of `ticket_ref` (CAIRN-123 goes to the project declaring CAIRN).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAgentInput {
    /// Without a ticket, `validated` draws a short name from the title.
    #[serde(default)]
    pub ticket_ref: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Names of the projects the agent works in, the main one first: one working folder each, on
    /// the same branch. `base_branch`, `worktree_path` and `in_place` only concern the main one.
    #[serde(default)]
    pub repos: Option<Vec<String>>,
    #[serde(default)]
    pub repo_path: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    /// The agent's workflow, in order; absent means the default workflow.
    #[serde(default)]
    pub steps: Option<Vec<PlannedStep>>,
    /// Brick the agent starts at; the ones before it are recorded as done outside Atlas.
    #[serde(default)]
    pub start_at: Option<String>,
    /// Why this workflow, shown in the chat.
    #[serde(default)]
    pub reason: Option<String>,
    /// Existing branch to work on, local or remote; absent means a new branch.
    #[serde(default)]
    pub branch: Option<String>,
    /// Branch the work starts from, instead of the project's. With `branch`, that branch is
    /// created from it when it exists nowhere.
    #[serde(default)]
    pub base_branch: Option<String>,
    /// Existing worktree to work in.
    #[serde(default)]
    pub worktree_path: Option<String>,
    /// Work in the main folder of the project, without a worktree.
    #[serde(default)]
    pub in_place: Option<bool>,
    /// New branch: its type (feat, fix...) and its short name.
    #[serde(default)]
    pub branch_type: Option<String>,
    #[serde(default)]
    pub branch_name: Option<String>,
    /// Merge request the work is about, for a review of an existing MR.
    #[serde(default)]
    pub mr_url: Option<String>,
    /// Channel the agent works for; absent opens one in its name.
    #[serde(default)]
    pub channel_id: Option<String>,
}

fn is_url(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && !value.contains(char::is_whitespace)
            && scheme.chars().next().is_some_and(|first| first.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.'))
    })
}

impl CreateAgentInput {
    /// The input trimmed and checked, or what is wrong with it.
    pub fn validated(mut self) -> Result<Self, Vec<Issue>> {
        let mut issues = Vec::new();
        let mut non_empty = |path: &str, value: &Option<String>| {
            if value.as_deref() == Some("") {
                issues.push(Issue::new(path, &tr!("texte vide", "empty text")));
            }
        };
        let trimmed = |value: Option<String>| value.map(|text| text.trim().to_owned());
        self.reason = trimmed(self.reason);
        self.branch = trimmed(self.branch);
        self.base_branch = trimmed(self.base_branch);
        self.worktree_path = trimmed(self.worktree_path);
        self.branch_type = trimmed(self.branch_type);
        self.branch_name = trimmed(self.branch_name);
        self.channel_id = trimmed(self.channel_id);
        self.repos = self
            .repos
            .map(|names| names.iter().map(|name| name.trim().to_owned()).collect());
        self.ticket_ref = self.ticket_ref.trim().to_owned();
        if self.ticket_ref.is_empty()
            && let Some(title) = self.title.as_deref().filter(|title| !title.trim().is_empty())
        {
            self.ticket_ref = to_camel_case(title);
        }
        non_empty("ticketRef", &Some(self.ticket_ref.clone()));
        non_empty("title", &self.title);
        non_empty("repoPath", &self.repo_path);
        non_empty("reason", &self.reason);
        non_empty("branch", &self.branch);
        non_empty("baseBranch", &self.base_branch);
        non_empty("worktreePath", &self.worktree_path);
        non_empty("branchName", &self.branch_name);
        non_empty("channelId", &self.channel_id);
        if let Some(names) = &self.repos {
            if names.is_empty() || names.iter().any(String::is_empty) {
                issues.push(Issue::new(
                    "repos",
                    &tr!(
                        "au moins un projet, aucun nom vide",
                        "at least one project, no empty name"
                    ),
                ));
            }
            if names
                .iter()
                .enumerate()
                .any(|(index, name)| names[..index].contains(name))
            {
                issues.push(Issue::new(
                    "repos",
                    &tr!("un projet est nommé deux fois", "a project is named twice"),
                ));
            }
            if self.repo_path.is_some() {
                issues.push(Issue::new(
                    "repos",
                    &tr!("repos ou repoPath, pas les deux", "repos or repoPath, not both"),
                ));
            }
        }
        if let Some(steps) = &self.steps {
            if steps.is_empty() {
                issues.push(Issue::new("steps", &tr!("au moins une brique", "at least one brick")));
            }
            if !steps.iter().all(|step| is_brick_id(&step.brick)) {
                issues.push(Issue::new(
                    "steps",
                    &tr!("identifiant de brique invalide", "invalid brick id"),
                ));
            }
        }
        if self.start_at.as_deref().is_some_and(|start| !is_brick_id(start)) {
            issues.push(Issue::new(
                "startAt",
                &tr!("identifiant de brique invalide", "invalid brick id"),
            ));
        }
        if self
            .branch_type
            .as_deref()
            .is_some_and(|kind| kind.is_empty() || !kind.chars().all(|c| c.is_ascii_lowercase()))
        {
            issues.push(Issue::new(
                "branchType",
                &tr!("lettres minuscules seulement", "lowercase letters only"),
            ));
        }
        if self.mr_url.as_deref().is_some_and(|url| !is_url(url)) {
            issues.push(Issue::new("mrUrl", &tr!("lien invalide", "invalid link")));
        }
        if issues.is_empty() { Ok(self) } else { Err(issues) }
    }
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
const MAX_PROJECT_MENTIONS: usize = 20;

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

/// The fields a finished step handed over: its section of the agent's file, in the order the brick asks for them.
pub type StepOutput = IndexMap<String, String>;

#[cfg(test)]
mod tests {
    use serde_json::json;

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
            kind: MessageKind::Launch,
            text: "Lancé avec le parcours par défaut.".into(),
            card: Some(MessageCard {
                merge_requests: vec!["https://github.test/team/shop/pull/4".into()],
                detail: Some("un test échoue".into()),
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
            kind: MessageKind::Text,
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
            kind: ChannelKind::Topic,
            title: "Paiement".into(),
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
            reason: Some("La lenteur se voit à peine.".into()),
            conditions: vec![LaunchCondition::Date {
                at: "2026-01-05T09:00:00.000Z".into(),
            }],
            priority: TaskPriority::High,
            priority_reason: Some("Le catalogue double.".into()),
            comments: vec![TaskComment {
                id: "comment-1".into(),
                role: MessageRole::User,
                text: "Sur quelle table ?".into(),
                created_at: "2026-01-01T11:00:00.000Z".into(),
            }],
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
            assigned: Some(AssignedView {
                author: "jane".into(),
                review: ReviewProgress::UpToDate,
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
            }],
            files: vec![FileChange {
                path: "src/export.rs".into(),
                previous_path: Some("src/csv.rs".into()),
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
                "messageRole": names_of::<MessageRole>(),
                "catalogueDecision": names_of::<CatalogueDecision>(),
                "toolId": names_of::<ToolId>(),
                "toolState": names_of::<ToolState>(),
                "channelKind": names_of::<ChannelKind>(),
                "channelState": names_of::<ChannelState>(),
                "cardKind": names_of::<CardKind>(),
                "cardState": names_of::<CardState>(),
                "decisionAuthor": names_of::<DecisionAuthor>(),
                "onboardingStep": names_of::<OnboardingStep>(),
                "taskState": names_of::<TaskState>(),
                "taskAuthor": names_of::<TaskAuthor>(),
                "taskPriority": names_of::<TaskPriority>(),
                "habitState": names_of::<HabitState>(),
                "riskLevel": names_of::<RiskLevel>(),
                "deliveryKind": names_of::<DeliveryKind>(),
                "deliveryApproval": names_of::<DeliveryApproval>(),
                "reviewProgress": names_of::<ReviewProgress>(),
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
            "deliveryDetail": delivery_detail,
            "channelDeletion": ChannelDeletionView {
                refusal: Some("Un agent travaille".into()),
                dependents: vec!["Export".into()],
            },
            "tools": [ToolView { id: ToolId::Claude, state: ToolState::Ready, detail: Some("2.1.0".into()) }],
            "jira": JiraView {
                site: "https://example.atlassian.net".into(),
                account: "Jane Doe".into(),
                problem: Some("Jira refuse le jeton".into()),
            },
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
