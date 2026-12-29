// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the agents: their workflow, their sessions, their plans and their terminal.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::{ChannelRef, MergeRequestView, StepUsage};
use crate::brick::Effort;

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

/// The fields a finished step handed over: its section of the agent's file, in the order the brick asks for them.
pub type StepOutput = IndexMap<String, String>;
