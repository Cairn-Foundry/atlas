// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tasks of the registry: what was put off, and what was said of it.

use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::contract::{
    LaunchCondition, MessageRole, StepField, TaskComment, TaskKind, TaskOrigin, TaskPriority, TaskState, TaskView,
};
use crate::error::{Error, Result};
use crate::language::tr;

use super::rows::{invalid, json_column};
use super::{Store, new_id};

/// Tasks that are over, kept in what the clients are told: the older ones stay in the registry.
const ENDED_SHOWN: usize = 100;

/// What a task says, written whole each time it changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskContent {
    pub title: String,
    pub summary: String,
    pub sections: Vec<StepField>,
    pub origins: Vec<TaskOrigin>,
    pub reason: Option<String>,
    pub conditions: Vec<LaunchCondition>,
    pub priority: TaskPriority,
    pub priority_reason: Option<String>,
    #[serde(default)]
    pub kind: TaskKind,
    /// Its place in the plan, the smallest first; a new one goes last.
    #[serde(default = "last_rank")]
    pub rank: u32,
    /// The user gave it its place: the plan of Atlas leaves it there.
    #[serde(default)]
    pub is_placed: bool,
    /// The plan of Atlas took it in.
    #[serde(default)]
    pub is_sorted: bool,
    #[serde(default)]
    pub is_outdated: bool,
    /// What the user was last told of it.
    #[serde(default)]
    pub told: Option<TaskNews>,
    /// The words of what came out of it, until the user is told.
    #[serde(default)]
    pub news: Option<String>,
    /// Atlas already looked into it by itself.
    pub is_explored: bool,
    /// When its work was handed to a channel.
    pub started_at: Option<String>,
    /// Still in the words of someone outside Atlas: no session that has tools reads it as it is.
    #[serde(default)]
    pub is_raw: bool,
    /// How many times its digest was asked for.
    #[serde(default)]
    pub digest_tries: u8,
    /// The channel it was found in, where its work goes on; none when it deserves its own.
    #[serde(default)]
    pub source_channel_id: Option<String>,
    /// What only the user can give for it to be done.
    #[serde(default)]
    pub missing: Option<String>,
    /// Atlas started it by itself.
    #[serde(default)]
    pub is_autonomous: bool,
}

const fn last_rank() -> u32 {
    u32::MAX
}

/// What there is to tell the user of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TaskNews {
    Started,
    Delivered,
    /// It waits for him.
    Asked,
    Outdated,
}

impl TaskNews {
    /// Whether it says how a work goes, and asks nothing.
    pub fn is_progress(self) -> bool {
        matches!(self, Self::Started | Self::Delivered)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRecord {
    pub id: String,
    pub state: TaskState,
    pub repo_path: Option<String>,
    /// Name of the declared project at `repo_path`.
    pub project: Option<String>,
    pub channel_id: Option<String>,
    pub content: TaskContent,
    pub created_at: String,
    pub updated_at: String,
}

const SELECT: &str = "SELECT tasks.*, repos.name AS project FROM tasks LEFT JOIN repos ON repos.path = tasks.repo_path";

fn to_task(row: &Row<'_>) -> rusqlite::Result<TaskRecord> {
    let state: String = row.get("state")?;
    let content: String = row.get("content")?;
    Ok(TaskRecord {
        id: row.get("id")?,
        state: TaskState::parse(&state).ok_or_else(|| invalid("state", &state))?,
        repo_path: row.get("repo_path")?,
        project: row.get("project")?,
        channel_id: row.get("channel_id")?,
        content: json_column("content", &content)?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

impl Store {
    pub fn add_task(&self, state: TaskState, repo_path: Option<&str>, content: &TaskContent) -> Result<TaskRecord> {
        let id = new_id();
        let stamp = self.stamp();
        self.db().execute(
            "INSERT INTO tasks (id, state, repo_path, content, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
            params![
                id,
                state.as_str(),
                repo_path,
                serde_json::to_string(content)?,
                stamp,
                stamp
            ],
        )?;
        self.require_task(&id)
    }

    pub fn get_task(&self, id: &str) -> Result<Option<TaskRecord>> {
        Ok(self
            .db()
            .query_row(&format!("{SELECT} WHERE tasks.id = ?"), [id], to_task)
            .optional()?)
    }

    pub fn require_task(&self, id: &str) -> Result<TaskRecord> {
        self.get_task(id)?
            .ok_or_else(|| Error::refusal(tr!("tâche inconnue : {id}", "unknown task: {id}")))
    }

    pub fn save_task(&self, task: &TaskRecord) -> Result<TaskRecord> {
        self.db().execute(
            "UPDATE tasks SET state = ?, repo_path = ?, channel_id = ?, content = ?, updated_at = ? WHERE id = ?",
            params![
                task.state.as_str(),
                task.repo_path,
                task.channel_id,
                serde_json::to_string(&task.content)?,
                self.stamp(),
                task.id
            ],
        )?;
        self.require_task(&task.id)
    }

    /// The tasks handed to a channel, over or not.
    pub fn tasks_of_channel(&self, channel_id: &str) -> Result<Vec<TaskRecord>> {
        let tasks = self
            .db()
            .prepare(&format!("{SELECT} WHERE tasks.channel_id = ? ORDER BY tasks.rowid"))?
            .query_map([channel_id], to_task)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tasks)
    }

    /// Whether a task, over or not, comes from the page at `url`.
    pub fn has_task_from(&self, url: &str) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS (SELECT 1 FROM tasks, json_each(tasks.content, '$.origins') AS origin
             WHERE json_extract(origin.value, '$.url') = ?)",
            [url],
            |row| row.get(0),
        )?)
    }

    /// The tasks that are not over, oldest first.
    pub fn open_tasks(&self) -> Result<Vec<TaskRecord>> {
        let tasks = self
            .db()
            .prepare(&format!(
                "{SELECT} WHERE state NOT IN ('done', 'dropped') ORDER BY tasks.rowid"
            ))?
            .query_map([], to_task)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tasks)
    }

    /// The latest tasks that are over, the last one ended first.
    pub fn ended_tasks(&self) -> Result<Vec<TaskRecord>> {
        let tasks = self
            .db()
            .prepare(&format!(
                "{SELECT} WHERE state IN ('done', 'dropped') ORDER BY tasks.updated_at DESC LIMIT {ENDED_SHOWN}"
            ))?
            .query_map([], to_task)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tasks)
    }

    pub fn add_task_comment(&self, task_id: &str, role: MessageRole, text: &str) -> Result<()> {
        self.db().execute(
            "INSERT INTO task_comments (id, task_id, role, text, created_at) VALUES (?, ?, ?, ?, ?)",
            params![new_id(), task_id, role.as_str(), text, self.stamp()],
        )?;
        Ok(())
    }

    /// Gives the comments of a task to the one it is merged into.
    pub fn move_task_comments(&self, from: &str, to: &str) -> Result<()> {
        self.db()
            .execute("UPDATE task_comments SET task_id = ? WHERE task_id = ?", [to, from])?;
        Ok(())
    }

    fn task_comments(&self, task_id: &str) -> Result<Vec<TaskComment>> {
        let comments = self
            .db()
            .prepare("SELECT * FROM task_comments WHERE task_id = ? ORDER BY created_at, rowid")?
            .query_map([task_id], |row| {
                let role: String = row.get("role")?;
                Ok(TaskComment {
                    id: row.get("id")?,
                    role: if role == MessageRole::User.as_str() {
                        MessageRole::User
                    } else {
                        MessageRole::Assistant
                    },
                    text: row.get("text")?,
                    created_at: row.get("created_at")?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(comments)
    }

    pub fn task_view(&self, task: TaskRecord) -> Result<TaskView> {
        let comments = self.task_comments(&task.id)?;
        let content = task.content;
        Ok(TaskView {
            id: task.id,
            title: content.title,
            summary: content.summary,
            sections: content.sections,
            state: task.state,
            project: task.project,
            channel_id: task.channel_id,
            origins: content.origins,
            kind: content.kind,
            rank: content.rank,
            is_sorted: content.is_sorted,
            is_outdated: content.is_outdated,
            reason: content.reason,
            conditions: content.conditions,
            priority: content.priority,
            priority_reason: content.priority_reason,
            missing: content.missing,
            comments,
            // Only the service knows what is under way.
            is_answering: false,
            digest: None,
            created_at: task.created_at,
            updated_at: task.updated_at,
        })
    }
}
