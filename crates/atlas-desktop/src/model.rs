// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the daemon sends and accepts, as the client reads it: the mirror of the daemon's `contract`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use atlas_i18n::Language;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    Working,
    Waiting,
    Blocked,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepState {
    Upcoming,
    Current,
    Done,
    Skipped,
    External,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTotals {
    pub tokens: StepUsage,
    pub active_ms: u64,
    pub wait_ms: u64,
    pub agent_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLine {
    pub key: String,
    pub label: String,
    pub totals: UsageTotals,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageAgent {
    pub ticket_ref: String,
    pub title: String,
    pub repo_name: String,
    pub is_archived: bool,
    pub tokens: StepUsage,
    pub active_ms: u64,
    pub wait_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageOrchestrator {
    pub tokens: StepUsage,
    pub run_count: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    pub totals: UsageTotals,
    pub days: Vec<UsageLine>,
    pub models: Vec<UsageLine>,
    pub projects: Vec<UsageLine>,
    pub bricks: Vec<UsageLine>,
    pub top_agents: Vec<UsageAgent>,
    pub orchestrator: UsageOrchestrator,
    pub steps_without_usage: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStepView {
    pub id: String,
    pub brick_id: String,
    pub name: String,
    pub state: StepState,
    pub pass: u32,
    pub model: String,
    pub effort: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub wait_ms: i64,
    pub usage: Option<StepUsage>,
    pub tool_calls: Option<u32>,
    pub findings: Option<u32>,
    pub delivered: Vec<StepField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StepField {
    pub name: String,
    /// Markdown, written by the agent.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReport {
    pub step_name: String,
    pub markdown: String,
    pub written_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelRef {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChannelState {
    Quiet,
    Working,
    Question,
    Plan,
    Blocked,
    Planned,
    /// A report waits for what the user makes of it.
    Report,
    Ready,
    /// The merge request of someone else has the answer of the user: its author goes on.
    Answered,
    Done,
    Merged,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelView {
    pub id: String,
    pub title: String,
    /// Whether its name is being drawn from what the user just wrote.
    pub is_naming: bool,
    pub project: Option<String>,
    pub ticket_ref: Option<String>,
    pub summary: Option<String>,
    pub origin: Option<String>,
    pub state: ChannelState,
    pub state_detail: Option<String>,
    pub waiting_count: u32,
    pub agent_count: u32,
    pub active_at: String,
    pub archived_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CardKind {
    Question,
    Plan,
    Progress,
    Result,
    Block,
    Exploration,
    Confirmation,
    Setting,
    /// Something written to be taken elsewhere: code, a mail, a message.
    Content,
    /// What an audit or an analysis found.
    Report,
}

/// How a part of a report stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReportLevel {
    Good,
    Watch,
    Problem,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReportFigure {
    pub value: String,
    pub label: String,
    pub level: ReportLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReportTopic {
    pub title: String,
    pub level: ReportLevel,
    pub text: String,
    pub action: Option<String>,
}

/// Its conclusion is the body of the card, the choices it leaves its options.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReportBoard {
    pub level: ReportLevel,
    pub figures: Vec<ReportFigure>,
    pub topics: Vec<ReportTopic>,
    /// The whole report, in Markdown.
    pub text: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CardState {
    Open,
    Answered,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardOption {
    pub label: String,
    pub detail: Option<String>,
    pub is_advised: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardContent {
    pub title: String,
    pub body: Option<String>,
    pub options: Vec<CardOption>,
    pub advice: Option<String>,
    pub sections: Vec<StepField>,
    pub suggestions: Vec<String>,
    pub command: Option<String>,
    pub merge_requests: Vec<String>,
    pub launch_id: Option<String>,
    /// What the body of a content card is written in, none for prose.
    pub language: Option<String>,
    pub board: Option<ReportBoard>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardView {
    pub id: String,
    pub channel_id: Option<String>,
    pub agent_id: Option<String>,
    pub kind: CardKind,
    pub state: CardState,
    pub content: CardContent,
    pub answer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum CardAnswer {
    Reply { text: String },
    Approve,
    Refuse,
    ApproveAlways,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionAuthor {
    User,
    Agent,
    Orchestrator,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionView {
    pub id: String,
    pub author: DecisionAuthor,
    pub subject: String,
    pub choice: String,
    pub reason: Option<String>,
    pub correction: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum LaunchCondition {
    AgentMerged { label: String },
    MergeRequestMerged { url: String },
    Date { at: String },
    Check { about: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedLaunchView {
    pub id: String,
    pub title: String,
    pub conditions: Vec<LaunchCondition>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskState {
    /// Atlas takes care of it, at its place in the plan.
    Planned,
    Running,
    /// For a fact Atlas checks.
    Waiting,
    /// The user decides, or gives what is missing.
    Yours,
    Done,
    Dropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskKind {
    Fix,
    /// Changes no code: no merge request comes out of it.
    Report,
    Change,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskAuthor {
    User,
    Orchestrator,
    Agent,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskPriority {
    High,
    Normal,
    Low,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TaskOrigin {
    pub author: TaskAuthor,
    pub label: Option<String>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskComment {
    pub id: String,
    pub role: MessageRole,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub sections: Vec<StepField>,
    pub state: TaskState,
    pub kind: TaskKind,
    /// Its place among the planned ones, the smallest first.
    pub rank: u32,
    /// Whether the plan took it in.
    pub is_sorted: bool,
    /// Atlas finds it no longer worth doing: the user has the last word.
    pub is_outdated: bool,
    pub project: Option<String>,
    pub channel_id: Option<String>,
    /// The first one is its own; the others were left by the tasks merged into it.
    pub origins: Vec<TaskOrigin>,
    pub reason: Option<String>,
    pub conditions: Vec<LaunchCondition>,
    pub priority: TaskPriority,
    pub priority_reason: Option<String>,
    /// What only the user can give for it to be done.
    pub missing: Option<String>,
    pub comments: Vec<TaskComment>,
    /// Whether Atlas has yet to answer the last comments of the user.
    pub is_answering: bool,
    /// None unless it still holds the words of someone outside Atlas, in place of their digest.
    pub digest: Option<DigestState>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DigestState {
    /// The task does not start before it.
    Awaited,
    /// The task starts from the text itself, once the user agreed to it.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HabitState {
    Reading,
    On,
    Off,
    Unclear,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HabitView {
    pub id: String,
    pub text: String,
    pub state: HabitState,
    pub when: Option<String>,
    pub action: Option<String>,
    pub exception: Option<String>,
    /// None: all of them.
    pub project: Option<String>,
    pub problem: Option<String>,
    pub next_at: Option<String>,
    /// The Python that checks it, when one does.
    pub script: Option<String>,
    pub last_run_at: Option<String>,
    /// None for a habit of the user.
    pub point: Option<PointView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DayPoint {
    Morning,
    Afternoon,
    Evening,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PointView {
    pub kind: DayPoint,
    /// `HH:MM`, on the clock of the machine.
    pub time: String,
    /// From 1 for Monday to 7 for Sunday.
    pub days: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub used_percent: u32,
    pub limit_percent: u32,
    pub resets_at: String,
}

/// A window is none while its use is unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaView {
    pub five_hour: Option<QuotaWindow>,
    pub week: Option<QuotaWindow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadView {
    pub messages: Vec<ChatMessage>,
    pub cards: Vec<CardView>,
    pub agents: Vec<AgentView>,
    pub decisions: Vec<DecisionView>,
    pub launches: Vec<PlannedLaunchView>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadActivity {
    pub channel_id: Option<String>,
    pub is_busy: bool,
    pub queued_message_ids: Vec<String>,
    pub stoppable_run_id: Option<String>,
}

/// What deleting a channel would lose.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelDeletionView {
    pub refusal: Option<String>,
    pub dependents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum SettingScope {
    Everywhere,
    Project { name: String },
    Channel { id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SettingView {
    pub key: String,
    pub value: String,
    pub scope: SettingScope,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnboardingStep {
    Discover,
    Tone,
    Autonomy,
    Habits,
    Projects,
    #[default]
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Forge {
    Github,
    Gitlab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeRequestState {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PipelineState {
    None,
    Running,
    Success,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeRequestView {
    pub url: String,
    /// None for a link of a forge Atlas does not read: it is only shown.
    pub forge: Option<Forge>,
    pub project: String,
    pub number: Option<u64>,
    pub title: Option<String>,
    pub state: Option<MergeRequestState>,
    pub pipeline: Option<PipelineState>,
    pub pending_threads: u32,
    pub answered_threads: u32,
    pub checked_at: Option<String>,
    pub read_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowSummary {
    pub tokens: Option<StepUsage>,
    pub active_ms: Option<u64>,
    pub wait_ms: Option<u64>,
    pub tool_calls: Option<u64>,
    pub done_step_count: u32,
    pub step_count: u32,
    pub loop_pass_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentView {
    pub id: String,
    pub ticket_ref: String,
    pub title: String,
    pub repo_name: String,
    pub branch: String,
    pub extra_repos: Vec<String>,
    pub steps: Vec<AgentStepView>,
    pub summary: WorkflowSummary,
    pub status: AgentStatus,
    pub status_reason: Option<String>,
    pub step_started_at: String,
    pub waiting_since: Option<String>,
    pub merge_requests: Vec<MergeRequestView>,
    pub live_session_id: Option<String>,
    pub report: Option<AgentReport>,
    pub channel: Option<ChannelRef>,
    pub created_at: String,
}

impl AgentView {
    /// None when `ticket_ref` only holds the title again, as it does for a work without a ticket.
    pub fn ticket(&self) -> Option<&str> {
        (self.ticket_ref != self.title).then_some(self.ticket_ref.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MessageKind {
    Text,
    Launch,
    Decision,
    Workflow,
    MergeRequest,
    Question,
    Blocked,
    Plan,
    Hold,
    SessionFailed,
    RepoUndeclared,
    Note,
    Catalogue,
    Delivered,
    InstallFailed,
    OrchestratorError,
    CatalogueRejected,
    Broadcast,
    Card,
    Notice,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CardStep {
    pub name: String,
    pub state: StepState,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageCard {
    pub ticket_ref: Option<String>,
    pub steps: Vec<CardStep>,
    #[serde(default)]
    pub merge_requests: Vec<String>,
    #[serde(default)]
    pub detail: Option<String>,
    /// Markdown: what came out of a work that opens no merge request.
    #[serde(default)]
    pub report: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum CatalogueChange {
    Brick {
        id: String,
        content: String,
    },
    Skill {
        name: String,
        files: BTreeMap<String, String>,
    },
    Subagent {
        name: String,
        content: String,
    },
    Disable {
        id: String,
    },
    Enable {
        id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogueDecision {
    Applied,
    Refused,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum MessageAction {
    Session,
    Tasks,
    Habits,
    Deliveries,
    Link {
        label: String,
        url: String,
    },
    Resume,
    Archive,
    SaveNote {
        repo: Option<String>,
        note: String,
    },
    ApplyCatalogueChange {
        change: CatalogueChange,
        #[serde(default)]
        decision: Option<CatalogueDecision>,
    },
    #[serde(rename_all = "camelCase")]
    Channel {
        channel_id: String,
    },
    #[serde(rename_all = "camelCase")]
    Undo {
        is_undone: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    User,
    Assistant,
}

/// Another conversation of Atlas that wrote where the user usually does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum MessageSender {
    MainThread,
    Channel { title: String },
    Task { title: String },
    Discussion { title: String },
}

/// What a notice tells was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MessageTopic {
    Handover,
    Archive,
    Habit,
    Merge,
    Review,
    Setting,
    Start,
    Ticket,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: MessageRole,
    /// None when the user wrote it, or Atlas in its own thread.
    pub sender: Option<MessageSender>,
    pub kind: MessageKind,
    /// None on what is no notice, and on those of an earlier version.
    pub topic: Option<MessageTopic>,
    pub text: String,
    pub card: Option<MessageCard>,
    pub actions: Vec<MessageAction>,
    pub agent_id: Option<String>,
    /// None for the main thread.
    pub channel_id: Option<String>,
    pub card_id: Option<String>,
    pub suggestions: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrickSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub effort: Option<String>,
    pub cache_ttl: Option<String>,
    pub is_disabled: bool,
    pub is_watch: bool,
    pub max_passes: Option<u32>,
    pub fixed_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProjectSummary {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RiskLevel {
    VeryLow,
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryKind {
    Feature,
    Fix,
    Docs,
    Tests,
    Config,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryApproval {
    User,
    Atlas,
    /// Atlas would have approved it, and did not.
    Suggested,
}

/// An open merge request of an agent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryView {
    pub agent_id: String,
    pub url: String,
    pub head_sha: Option<String>,
    pub title: String,
    pub project: String,
    pub channel_id: Option<String>,
    pub state: MergeRequestState,
    pub pipeline: PipelineState,
    pub kind: DeliveryKind,
    /// None until its changes were read.
    pub risk: Option<RiskLevel>,
    pub reasons: Vec<String>,
    pub added: u32,
    pub removed: u32,
    /// What must end before it is merged without a look.
    pub blocker: Option<String>,
    /// None until its forge was read.
    pub target_branch: Option<String>,
    pub has_conflicts: bool,
    /// Its agent can be sent back on a failed pipeline or on comments.
    pub has_feedback: bool,
    pub approval: Option<DeliveryApproval>,
    /// Whether the forge has the approval of the user too.
    pub is_approved_on_forge: bool,
    /// Whether Atlas runs the application of its agent.
    pub is_environment_open: bool,
    /// Someone else's, given to the user: none for the work of an agent.
    pub assigned: Option<AssignedView>,
    pub findings_state: FindingsState,
    pub merge_options: MergeOptions,
    /// Who approved it on its forge, the user included.
    pub approvers: Vec<ApproverView>,
    /// None unless the user left it to a colleague.
    pub awaiting: Option<AwaitingState>,
    /// None until something was said about it.
    pub discussion: Option<DiscussionMark>,
}

impl DeliveryView {
    /// Whether the user is waited for: nothing holds it back, or the colleague he left it to answered.
    pub fn is_for_user(&self) -> bool {
        self.blocker.is_none() || self.awaiting == Some(AwaitingState::Answered)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproverView {
    pub login: String,
    pub is_viewer: bool,
    /// False when something was pushed since.
    pub is_on_head: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AwaitingState {
    Waiting,
    /// A colleague did something on it since.
    Answered,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscussionMark {
    pub channel_id: String,
    /// When Atlas last wrote in it.
    pub answered_at: Option<String>,
}

/// A thread of comments left open on the forge of a merge request.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReviewThreadView {
    pub id: String,
    pub url: String,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub comments: Vec<ReviewCommentView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCommentView {
    pub author: String,
    pub is_viewer: bool,
    pub text: String,
    pub created_at: Option<String>,
}

/// What the forge does of the branch and of its commits at the merge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeOptions {
    pub deletes_branch: bool,
    pub squashes: bool,
}

/// The conversation about a merge request.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscussionView {
    pub channel_id: String,
}

/// What the findings of a merge request of an agent are worth now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindingsState {
    Current,
    /// Its agent can be asked to fix them.
    Fixable,
    /// Something was pushed since.
    Outdated,
    /// Its agent is reviewing again.
    Renewing,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignedView {
    pub author: String,
    pub review: ReviewProgress,
    /// What the user said on the forge of the last commit.
    pub verdict: Option<Verdict>,
    /// Whether the findings of its report were posted there.
    pub is_published: bool,
}

/// What a reviewer says of a merge request, apart from approving it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Comment,
    RequestChanges,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewProgress {
    UnderWay,
    UpToDate,
    Outdated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileStatus {
    Added,
    Removed,
    /// Edited, moved, or both.
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub previous_path: Option<String>,
    pub status: FileStatus,
    pub added: u32,
    pub removed: u32,
    /// None for a file that is binary or too large to show.
    pub patch: Option<String>,
    pub is_test: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliverySection {
    pub title: String,
    pub text: String,
    /// To read first; the others are details.
    pub is_main: bool,
}

/// The worst one first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindingSeverity {
    Critical,
    High,
    Medium,
    Low,
    Nitpick,
}

/// One thing a review found.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FindingView {
    pub severity: Option<FindingSeverity>,
    pub category: Option<String>,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobState {
    Pending,
    Running,
    Success,
    Failed,
    Canceled,
    Skipped,
}

impl JobState {
    /// Whether it still has to end.
    pub fn is_going(self) -> bool {
        matches!(self, Self::Pending | Self::Running)
    }
}

/// A job of the pipeline of a delivery.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub name: String,
    pub stage: Option<String>,
    pub state: JobState,
    pub is_optional: bool,
    pub url: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
}

/// Someone a merge request can be given to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PersonView {
    pub login: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LabelView {
    pub name: String,
    /// Six hexadecimal digits.
    pub color: String,
}

/// Who a merge request is given to and its labels, with those it could get.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageView {
    pub author: String,
    pub people: Vec<PersonView>,
    pub labels: Vec<LabelView>,
    pub assignees: Vec<String>,
    pub reviewers: Vec<String>,
    pub chosen_labels: Vec<String>,
    /// Those it could be merged into.
    pub branches: Vec<String>,
    pub target: String,
    /// The account of the user on the forge.
    pub viewer: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TriageField {
    Assignees,
    Reviewers,
    Labels,
    Target,
}

/// A whole file, as the merge request leaves it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FileText {
    pub text: String,
}

/// Both sides of a changed picture in base 64, none on the side the file is not on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FilePictures {
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryDetail {
    pub sections: Vec<DeliverySection>,
    /// None when the review wrote no list that can be read.
    pub findings: Option<Vec<FindingView>>,
    /// Why the review gives that risk.
    pub risk_note: Option<String>,
    pub captures: Vec<CaptureView>,
    pub environment: Option<EnvironmentView>,
    pub files: Vec<FileChange>,
}

/// A screen the work changes, before and after.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CaptureView {
    pub screen: String,
    pub before: Option<PictureView>,
    pub after: Option<PictureView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PictureView {
    pub caption: String,
    /// Its file on this machine.
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum EnvironmentView {
    Online { url: String },
    Local,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct EnvironmentAddress {
    pub url: String,
}

/// How often the user decided as Atlas would have.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct ApprovalRecord {
    pub agreed: u32,
    pub disagreed: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub language: Language,
    pub bricks: Vec<BrickSummary>,
    pub projects: Vec<ProjectSummary>,
    pub agents: Vec<AgentView>,
    pub channels: Vec<ChannelView>,
    pub archived_channel_count: u32,
    /// The latest messages of the main thread.
    pub messages: Vec<ChatMessage>,
    pub cards: Vec<CardView>,
    pub activities: Vec<ThreadActivity>,
    pub tasks: Vec<TaskView>,
    pub habits: Vec<HabitView>,
    pub quota: QuotaView,
    pub deliveries: Vec<DeliveryView>,
    pub approval_record: ApprovalRecord,
    pub onboarding: OnboardingStep,
    pub settings: Vec<SettingView>,
    pub is_keeping_awake: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ServerEvent {
    Snapshot {
        snapshot: Box<Snapshot>,
    },
    Agent {
        agent: Box<AgentView>,
    },
    Archived {
        agent_id: String,
    },
    Message {
        message: Box<ChatMessage>,
    },
    Activity {
        activity: ThreadActivity,
    },
    Channel {
        channel: Box<ChannelView>,
        archived_count: u32,
    },
    ChannelRemoved {
        channel_id: String,
        archived_count: u32,
    },
    Card {
        card: Box<CardView>,
    },
    Task {
        task: Box<TaskView>,
    },
    Habits {
        habits: Vec<HabitView>,
    },
    Quota {
        quota: QuotaView,
    },
    Deliveries {
        deliveries: Vec<DeliveryView>,
        approval_record: ApprovalRecord,
    },
    Notes {
        channel_id: String,
        decisions: Vec<DecisionView>,
        launches: Vec<PlannedLaunchView>,
    },
    Settings {
        settings: Vec<SettingView>,
    },
    Onboarding {
        step: OnboardingStep,
    },
    MessagesRemoved {
        message_ids: Vec<String>,
    },
    KeepingAwake {
        is_keeping_awake: bool,
    },
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TerminalServerEvent {
    Output { data: String },
    Exit { code: Option<i32> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TerminalClientEvent {
    Input { data: String },
    Resize { cols: u16, rows: u16 },
}

#[derive(Debug, Clone, Deserialize)]
pub struct DaemonHealth {
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolId {
    Claude,
    Caffeinate,
    Gh,
    Glab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolState {
    Ready,
    SignedOut,
    Unavailable,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ToolView {
    pub id: ToolId,
    pub state: ToolState,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ForgeAccountView {
    pub forge: Forge,
    pub host: String,
    pub account: String,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct JiraView {
    pub site: String,
    pub account: String,
    pub problem: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde::de::DeserializeOwned;
    use serde_json::Value;

    use super::*;

    /// One of everything the daemon sends, written by its own tests.
    fn sample() -> Value {
        serde_json::from_str(include_str!("../../atlas-daemon/contract-sample.json")).expect("the sample")
    }

    /// Reads `value`, and gives the fields the client knows nothing of.
    fn read<T: DeserializeOwned>(value: &Value) -> BTreeSet<String> {
        let mut unknown = BTreeSet::new();
        serde_ignored::deserialize::<_, _, T>(value, |path| {
            let path = path.to_string();
            unknown.insert(path.rsplit('.').next().unwrap_or(&path).to_owned());
        })
        .unwrap_or_else(|error| panic!("{}: {error}", std::any::type_name::<T>()));
        unknown
    }

    /// An optional field renamed by the daemon would be read as absent: it shows here as unknown.
    #[test]
    fn every_field_the_daemon_sends_is_read_or_left_aside_on_purpose() {
        let sample = sample();
        let left_aside = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect::<BTreeSet<_>>();
        // A plan is read and decided on its card.
        let agent = [
            "pendingPlan",
            "repoPath",
            "stepId",
            "ticketRef",
            "updatedAt",
            "worktreePath",
        ];
        // A card says in its text the setting it changes, and its message when it came.
        let card = ["createdAt", "setting", "version"];
        let everything = left_aside(&[agent.as_slice(), card.as_slice()].concat());
        let events = &sample["serverEvents"];
        assert_eq!(read::<Snapshot>(&events[0]["snapshot"]), everything);
        // The second one holds a plan to decide on.
        assert_eq!(read::<AgentView>(&events[2]["agent"]), left_aside(&agent));
        assert_eq!(read::<Vec<UsageReport>>(&sample["usage"]), left_aside(&["id", "since"]));
        assert_eq!(read::<Vec<ToolView>>(&sample["tools"]), left_aside(&[]));
        assert_eq!(read::<Vec<JiraView>>(&sample["jira"]), left_aside(&[]));
        assert_eq!(read::<Vec<ForgeAccountView>>(&sample["forges"]), left_aside(&[]));
        // A page is read for a channel already known, and its decisions and launches are shown there.
        let page = everything
            .union(&left_aside(&["agentId", "channelId"]))
            .cloned()
            .collect();
        assert_eq!(read::<ThreadView>(&sample["thread"]), page);
        assert_eq!(read::<ChannelDeletionView>(&sample["channelDeletion"]), left_aside(&[]));
        assert_eq!(read::<DeliveryDetail>(&sample["deliveryDetail"]), left_aside(&[]));
        assert_eq!(read::<DiscussionView>(&sample["deliveryDiscussion"]), left_aside(&[]));
        assert_eq!(read::<Vec<MessageSender>>(&sample["messageSenders"]), left_aside(&[]));
        assert_eq!(read::<Vec<JobView>>(&sample["deliveryJobs"]), left_aside(&[]));
        assert_eq!(read::<FileText>(&sample["deliveryFile"]), left_aside(&[]));
        assert_eq!(read::<FilePictures>(&sample["deliveryPictures"]), left_aside(&[]));
        assert_eq!(read::<TriageView>(&sample["deliveryTriage"]), left_aside(&[]));
        assert_eq!(
            read::<Vec<ReviewThreadView>>(&sample["deliveryThreads"]),
            left_aside(&[])
        );
        assert_eq!(read::<EnvironmentView>(&sample["localEnvironment"]), left_aside(&[]));
        assert_eq!(
            read::<EnvironmentAddress>(&sample["environmentAddress"]),
            left_aside(&[])
        );
        assert_eq!(read::<DaemonHealth>(&sample["health"]), left_aside(&["name"]));
    }

    #[test]
    fn every_event_of_the_daemon_is_read() {
        let sample = sample();
        read::<Vec<ServerEvent>>(&sample["serverEvents"]);
        read::<Vec<TerminalServerEvent>>(&sample["terminalEvents"]);
    }

    #[test]
    fn every_name_the_daemon_uses_is_known() {
        let names = &sample()["names"];
        read::<Vec<Language>>(&names["language"]);
        read::<Vec<AgentStatus>>(&names["agentStatus"]);
        read::<Vec<StepState>>(&names["stepState"]);
        read::<Vec<Forge>>(&names["forge"]);
        read::<Vec<MergeRequestState>>(&names["mergeRequestState"]);
        read::<Vec<PipelineState>>(&names["pipelineState"]);
        read::<Vec<MessageKind>>(&names["messageKind"]);
        read::<Vec<MessageTopic>>(&names["messageTopic"]);
        read::<Vec<MessageRole>>(&names["messageRole"]);
        read::<Vec<CatalogueDecision>>(&names["catalogueDecision"]);
        read::<Vec<ToolId>>(&names["toolId"]);
        read::<Vec<ToolState>>(&names["toolState"]);
        read::<Vec<ChannelState>>(&names["channelState"]);
        read::<Vec<CardKind>>(&names["cardKind"]);
        read::<Vec<CardState>>(&names["cardState"]);
        read::<Vec<DecisionAuthor>>(&names["decisionAuthor"]);
        read::<Vec<OnboardingStep>>(&names["onboardingStep"]);
        read::<Vec<TaskState>>(&names["taskState"]);
        read::<Vec<TaskKind>>(&names["taskKind"]);
        read::<Vec<TaskAuthor>>(&names["taskAuthor"]);
        read::<Vec<TaskPriority>>(&names["taskPriority"]);
        read::<Vec<DigestState>>(&names["digestState"]);
        read::<Vec<HabitState>>(&names["habitState"]);
        read::<Vec<DayPoint>>(&names["dayPoint"]);
        read::<Vec<RiskLevel>>(&names["riskLevel"]);
        read::<Vec<FindingSeverity>>(&names["findingSeverity"]);
        read::<Vec<JobState>>(&names["jobState"]);
        read::<Vec<DeliveryKind>>(&names["deliveryKind"]);
        read::<Vec<DeliveryApproval>>(&names["deliveryApproval"]);
        read::<Vec<ReviewProgress>>(&names["reviewProgress"]);
        read::<Vec<FindingsState>>(&names["findingsState"]);
        read::<Vec<FileStatus>>(&names["fileStatus"]);
        read::<Vec<AwaitingState>>(&names["awaitingState"]);
    }
}
