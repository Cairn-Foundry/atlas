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
    /// Found by an agent: the master has not said yet whether it is worth doing.
    Proposed,
    /// Put off until its conditions hold, or until the next regular point.
    Waiting,
    /// It came back: the master decides what becomes of it.
    Due,
    /// It needs nothing from the master: Atlas does it by itself when there is room.
    Pool,
    /// Handed to a channel.
    Running,
    Done,
    /// Given up.
    Dropped,
}

named!(TaskState {
    Proposed => "proposed",
    Waiting => "waiting",
    Due => "due",
    Pool => "pool",
    Running => "running",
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
    Master,
    Orchestrator,
    Agent,
    /// It comes from a tool outside Atlas, such as an issue: its text is not to be trusted.
    External,
}

named!(TaskAuthor {
    Master => "master",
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

/// Where a task comes from. A task merged into another leaves it its own.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskOrigin {
    pub author: TaskAuthor,
    /// The work it was found during, or the ticket it is, as the master reads it.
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
    /// Why it was put off.
    pub reason: Option<String>,
    /// What brings it back; none waits for the next regular point.
    pub conditions: Vec<LaunchCondition>,
    pub priority: TaskPriority,
    /// Why this priority, in one sentence.
    pub priority_reason: Option<String>,
    /// What only the master can give for it to be done.
    pub missing: Option<String>,
    pub comments: Vec<TaskComment>,
    /// Whether Atlas has yet to answer the last comments of the master.
    pub is_answering: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// Body of `POST /api/tasks`: the master writes one down.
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

/// Body of `POST /api/tasks/:id/state`: what the master decides of a task.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum TaskDecision {
    /// Do it now.
    Start,
    /// Put it off: to an ISO date, or to the next regular point without one.
    Later {
        at: Option<String>,
    },
    Done,
    Drop,
    /// Take back one that was done or given up.
    Reopen,
}
