// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the daemon sends and accepts, as the client reads it: the mirror of the daemon's `contract`.

use std::collections::BTreeMap;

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
pub struct FeatureView {
    pub id: String,
    pub title: String,
    pub epic_ref: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPlanView {
    pub step_id: String,
    pub step_name: String,
    pub version: u32,
    pub submitted_at: String,
    pub fields: Vec<StepField>,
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
pub struct ArchivedWorkflowView {
    pub id: String,
    pub ticket_ref: String,
    pub title: String,
    pub repo_name: String,
    pub branch: String,
    pub archived_at: String,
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
    pub feature: Option<FeatureView>,
    pub pending_plan: Option<PendingPlanView>,
    pub created_at: String,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub role: MessageRole,
    pub kind: MessageKind,
    pub text: String,
    pub card: Option<MessageCard>,
    pub actions: Vec<MessageAction>,
    pub agent_id: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub language: Language,
    pub bricks: Vec<BrickSummary>,
    pub projects: Vec<ProjectSummary>,
    pub agents: Vec<AgentView>,
    pub messages: Vec<ChatMessage>,
    pub orchestrator_busy: bool,
    pub queued_message_ids: Vec<String>,
    pub stoppable_run_id: Option<String>,
    pub is_keeping_awake: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ServerEvent {
    Snapshot { snapshot: Box<Snapshot> },
    Agent { agent: Box<AgentView> },
    Archived { agent_id: String },
    Message { message: Box<ChatMessage> },
    Orchestrator { busy: bool },
    Queued { message_ids: Vec<String> },
    Running { run_id: Option<String> },
    MessagesRemoved { message_ids: Vec<String> },
    KeepingAwake { is_keeping_awake: bool },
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
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub name: String,
    pub path: String,
    pub remote_url: Option<String>,
    pub base_branch: Option<String>,
    pub agent_count: u32,
    pub notes: Vec<String>,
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
        let agent = ["repoPath", "stepId", "updatedAt", "worktreePath"];
        let events = &sample["serverEvents"];
        assert_eq!(read::<Snapshot>(&events[0]["snapshot"]), left_aside(&agent));
        // The second one holds a plan to decide on.
        assert_eq!(read::<AgentView>(&events[2]["agent"]), left_aside(&agent));
        assert_eq!(read::<Vec<UsageReport>>(&sample["usage"]), left_aside(&["id", "since"]));
        assert_eq!(read::<Vec<ProjectView>>(&sample["projects"]), left_aside(&[]));
        assert_eq!(read::<Vec<ToolView>>(&sample["tools"]), left_aside(&[]));
        assert_eq!(
            read::<Vec<ArchivedWorkflowView>>(&sample["archivedWorkflows"]),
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
        read::<Vec<MessageRole>>(&names["messageRole"]);
        read::<Vec<CatalogueDecision>>(&names["catalogueDecision"]);
        read::<Vec<ToolId>>(&names["toolId"]);
        read::<Vec<ToolState>>(&names["toolState"]);
    }
}
