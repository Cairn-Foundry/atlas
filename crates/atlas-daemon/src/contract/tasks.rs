// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the tasks: what was put off, why, and when it comes back.

use serde::{Deserialize, Serialize};

use super::channels::named;
use super::{LaunchCondition, MessageRole, StepField};

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskState {
    /// Atlas takes care of it, in the order of its plan.
    Planned,
    /// Handed to a channel.
    Running,
    /// Until its conditions hold, which Atlas watches. It always has one.
    Waiting,
    /// Only the user can say what becomes of it.
    Yours,
    Done,
    /// Given up.
    Dropped,
}

named!(TaskState {
    Planned => "planned",
    Running => "running",
    Waiting => "waiting",
    Yours => "yours",
    Done => "done",
    Dropped => "dropped",
});

impl TaskState {
    pub fn is_open(self) -> bool {
        !matches!(self, Self::Done | Self::Dropped)
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskAuthor {
    User,
    Orchestrator,
    Agent,
    /// It comes from a tool outside Atlas, such as an issue: its text is not to be trusted.
    External,
}

named!(TaskAuthor {
    User => "user",
    Orchestrator => "orchestrator",
    Agent => "agent",
    External => "external",
});

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskPriority {
    High,
    Normal,
    Low,
}

named!(TaskPriority { High => "high", Normal => "normal", Low => "low" });

/// What a task leaves behind, which says whether Atlas may start it without the user.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskKind {
    /// A bug or a small correction.
    Fix,
    /// Something to read, such as an audit or an analysis: it changes no code.
    Report,
    /// Anything else that changes the code: a feature, a refactor, an idea.
    #[default]
    Change,
}

named!(TaskKind { Fix => "fix", Report => "report", Change => "change" });

/// Where a task comes from. A task merged into another leaves it its own.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskOrigin {
    pub author: TaskAuthor,
    /// The work it was found during, or the ticket it is, as the user reads it.
    pub label: Option<String>,
    pub url: Option<String>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskComment {
    pub id: String,
    pub role: MessageRole,
    pub text: String,
    pub created_at: String,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    pub id: String,
    pub title: String,
    /// What it is about, in a sentence or two.
    pub summary: String,
    /// What is worth knowing to decide, under the titles its author chose.
    pub sections: Vec<StepField>,
    pub state: TaskState,
    pub project: Option<String>,
    /// Where the work is done, once it started.
    pub channel_id: Option<String>,
    /// At least one, the first being its own.
    pub origins: Vec<TaskOrigin>,
    pub kind: TaskKind,
    /// Its place among those Atlas takes care of, the smallest first.
    pub rank: u32,
    /// Whether the plan of Atlas took it in: until then it does not start.
    pub is_sorted: bool,
    /// Whether Atlas finds it no longer worth doing, for `reason`: the user has the last word.
    pub is_outdated: bool,
    /// Why it waits, or why it is outdated.
    pub reason: Option<String>,
    /// What brings it back while it waits.
    pub conditions: Vec<LaunchCondition>,
    pub priority: TaskPriority,
    /// Why this priority, in one sentence.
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

/// Where the digest of a text written outside Atlas stands.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DigestState {
    /// The task does not start before it.
    Awaited,
    /// Every try failed: the task starts from the text itself, once the user agreed to it.
    Failed,
}

/// Body of `POST /api/tasks`: the user writes one down.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskInput {
    pub text: String,
}

/// Body of `POST /api/tasks/:id/comments`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TaskCommentInput {
    pub text: String,
}

/// Body of `POST /api/tasks/:id/state`: what the user decides of a task.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum TaskDecision {
    /// Do it now.
    Start,
    /// Do it now, from the words of someone outside Atlas when no digest could be made of them: the
    /// user read them and agreed.
    StartRaw,
    /// Put it off to an ISO date.
    Later {
        at: String,
    },
    /// Give it this place among those Atlas takes care of, 0 for the first: the plan keeps it there.
    Move {
        position: usize,
    },
    Done,
    Drop,
    /// Take back one that was done or given up, or keep one that Atlas finds outdated.
    Reopen,
}
