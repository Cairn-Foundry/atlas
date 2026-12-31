// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Persistence for agents, sessions, chat and broadcasts: one SQLite file, synchronous access.
//!
//! The schema and its migrations go back to the first version of Atlas: a registry created by any
//! earlier version opens as it is.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, Utc};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::brick::Effort;
use crate::clock::{Clock, iso};
use crate::contract::{
    AgentStatus, ChannelRef, ChatMessage, MergeRequestState, MessageAction, MessageCard, MessageKind, MessageRole,
    MessageSender, MessageTopic, PipelineState, RepoView, SessionView, StepOutput, StepState, StepUsage,
};
use crate::error::{Error, Result};
use crate::forge::{FailedJob, ForgeReading, ForgeThread, Reviews};
use crate::language::tr;

mod captures;
mod cards;
mod channels;
mod conversion;
mod deliveries;
mod habits;
mod rows;
mod schema;
mod settings;
mod tasks;
#[cfg(test)]
pub(crate) mod tests;
mod tickets;

pub use captures::CaptureRecord;
pub use cards::NewCard;
pub use channels::{ChannelPatch, ChannelRecord, NewChannel, NewDecision, PlannedLaunch};
pub use conversion::CONVERTED_KEY;
pub use deliveries::{Assignment, DeliveryContent, SettledCommit};
pub use habits::{HabitContent, HabitEvent, HabitMoment, HabitRecord, HabitWindow};
pub use settings::SettingChange;
pub use tasks::{TaskContent, TaskNews, TaskRecord};
pub use tickets::TicketMove;

use rows::{to_agent, to_merge_request, to_message, to_repo, to_session, to_step, to_usage_run, to_usage_step};
pub use rows::{to_agent_view, to_archived_workflow_view};
use schema::{SCHEMA, migrate};

/// A step of an agent's workflow, with what the daemon keeps besides the public view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRecord {
    pub id: String,
    pub brick_id: String,
    pub name: String,
    pub state: StepState,
    /// Review pass, 1 for anything that is not a repeated review.
    pub pass: u32,
    pub model: String,
    pub effort: Option<Effort>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub wait_ms: i64,
    pub usage: Option<StepUsage>,
    /// Tools the step's session and its subagents called, read with the usage.
    pub tool_calls: Option<u32>,
    /// Fields handed to `complete_step`: the step's section of the agent's file.
    pub output: Option<StepOutput>,
    /// Session the step last ran in.
    pub session_id: Option<String>,
    /// Commit the worktree was at when the step ended; the next review pass starts from it.
    pub head_sha: Option<String>,
    /// Review steps: findings at the threshold reported by the pass.
    pub findings: Option<u32>,
    /// ISO date `output` was handed to the user, none when no decision of his is awaited.
    pub submitted_at: Option<String>,
    /// How many times the step was handed to the user: tells his decision which version it is about.
    pub submissions: u32,
}

/// Another project the agent also works in, in a worktree on the branch of its work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraWorkspace {
    pub repo_name: String,
    pub repo_path: String,
    pub worktree_path: String,
    pub branch: String,
    pub base_branch: String,
}

/// A merge request of an agent: its link, what its forge last said, and the threads the agent answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeRequestRecord {
    pub url: String,
    pub title: Option<String>,
    pub state: Option<MergeRequestState>,
    pub pipeline: Option<PipelineState>,
    pub head_sha: Option<String>,
    /// The threads still open at the last reading.
    pub threads: Vec<ForgeThread>,
    pub failed_jobs: Vec<FailedJob>,
    /// For each thread the agent answered, its last answer.
    pub answers: BTreeMap<String, ThreadAnswer>,
    pub checked_at: Option<String>,
    pub read_error: Option<String>,
    pub target_branch: Option<String>,
    pub has_conflicts: bool,
    pub reviews: Reviews,
}

impl MergeRequestRecord {
    /// Open threads waiting for an answer: never answered, or someone wrote after the answer.
    pub fn pending_threads(&self) -> impl Iterator<Item = &ForgeThread> {
        self.threads
            .iter()
            .filter(|thread| is_pending(thread, self.answers.get(&thread.id)))
    }
}

fn is_pending(thread: &ForgeThread, answer: Option<&ThreadAnswer>) -> bool {
    if answer.is_some_and(|answer| answer.note_id == thread.last_note_id) {
        return false;
    }
    let Some(last) = thread.notes.last() else {
        return true;
    };
    // The agent shares the user's account: its last word in a thread of someone else is an answer.
    if last.is_viewer {
        return answer.is_none() && thread.notes.iter().all(|note| note.is_viewer);
    }
    // After the answer, what bots wrote before the last push is an acknowledgement.
    let is_reply =
        |index: usize| thread.notes[index].is_viewer && thread.notes[..index].iter().any(|note| !note.is_viewer);
    let answered_at = answer
        .and_then(|answer| thread.notes.iter().position(|note| note.id == answer.note_id))
        .or_else(|| (0..thread.notes.len()).rev().find(|&index| is_reply(index)));
    let is_acknowledged = answered_at.is_some_and(|index| thread.notes[index + 1..].iter().all(|note| note.is_bot));
    !(is_acknowledged && last.is_before_push)
}

/// The agent's answer in a thread: the comment it posted, or the one it left unanswered, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadAnswer {
    pub note_id: String,
    pub answered_at: String,
    /// Nothing was posted: `note_id` is the last comment the agent judged to await no answer.
    #[serde(default)]
    pub is_silent: bool,
}

/// What goes with the text of a chat message.
#[derive(Debug, Clone, Default)]
pub struct MessageExtras {
    pub kind: Option<MessageKind>,
    pub topic: Option<MessageTopic>,
    pub sender: Option<MessageSender>,
    pub card: Option<MessageCard>,
    pub actions: Vec<MessageAction>,
    /// The channel it goes to; the one of its agent when none is given, else the main thread.
    pub channel_id: Option<String>,
    /// The card it shows.
    pub card_id: Option<String>,
    pub suggestions: Vec<String>,
}

impl MessageExtras {
    /// Those of a line that tells what Atlas did.
    pub fn notice(topic: MessageTopic) -> Self {
        Self {
            kind: Some(MessageKind::Notice),
            topic: Some(topic),
            ..Self::default()
        }
    }
}

/// Internal agent state: the public view plus the bookkeeping the daemon needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRecord {
    pub id: String,
    /// What the agent goes by: its ticket, or its title when it has none. `ticket` tells them apart.
    pub ticket_ref: String,
    pub title: String,
    pub repo_name: String,
    pub repo_path: String,
    pub worktree_path: String,
    pub branch: String,
    /// Branch the agent's work is compared to in review.
    pub base_branch: String,
    pub step_id: String,
    pub steps: Vec<StepRecord>,
    pub workspaces: Vec<ExtraWorkspace>,
    pub status: AgentStatus,
    pub status_reason: Option<String>,
    pub step_started_at: String,
    /// Milliseconds spent waiting for the user during the current step, excluded from thresholds.
    pub step_wait_ms: i64,
    pub waiting_since: Option<String>,
    pub merge_requests: Vec<MergeRequestRecord>,
    pub live_session_id: Option<String>,
    pub threshold_alerted: bool,
    pub note: Option<String>,
    /// Consecutive Stop-hook refusals, reset whenever the agent makes progress.
    pub stop_blocks: u32,
    /// False when the agent works in a folder Atlas did not create: it is never removed.
    pub owns_worktree: bool,
    /// ISO date the agent left the board, none while it is on it.
    pub archived_at: Option<String>,
    pub channel: Option<ChannelRef>,
    pub created_at: String,
    pub updated_at: String,
}

impl AgentRecord {
    pub fn ticket(&self) -> Option<&str> {
        (self.ticket_ref != self.title).then_some(self.ticket_ref.as_str())
    }

    /// Its ticket and its title, or its title alone.
    pub fn full_name(&self) -> String {
        match self.ticket() {
            Some(ticket) => format!("{ticket} ({})", self.title),
            None => self.title.clone(),
        }
    }

    pub fn current_step(&self) -> Option<&StepRecord> {
        self.steps.iter().find(|step| step.state == StepState::Current)
    }

    /// Its workflow over, its session reopened for a task or a question: it works without a step.
    pub fn is_reopened(&self) -> bool {
        self.status != AgentStatus::Done && self.current_step().is_none()
    }

    pub fn upcoming_steps(&self) -> impl Iterator<Item = &StepRecord> {
        self.steps.iter().filter(|step| step.state == StepState::Upcoming)
    }
}

impl StepRecord {
    /// A step whose result the next ones can read: done in Atlas, or declared done outside it.
    pub fn is_finished(&self) -> bool {
        matches!(self.state, StepState::Done | StepState::External)
    }
}

/// What changes on an agent; a field left at none keeps its value.
#[derive(Debug, Clone, Default)]
pub struct AgentPatch {
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    pub base_branch: Option<String>,
    pub step_id: Option<String>,
    pub status: Option<AgentStatus>,
    pub status_reason: Option<Option<String>>,
    pub step_started_at: Option<String>,
    pub step_wait_ms: Option<i64>,
    pub waiting_since: Option<Option<String>>,
    pub live_session_id: Option<Option<String>>,
    pub threshold_alerted: Option<bool>,
    pub stop_blocks: Option<u32>,
    pub owns_worktree: Option<bool>,
    pub archived_at: Option<Option<String>>,
    pub channel_id: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStep {
    pub brick_id: String,
    pub name: String,
    pub model: String,
    pub effort: Option<Effort>,
    pub state: StepState,
    pub pass: u32,
}

/// What changes on a step; a field left at none keeps its value.
#[derive(Debug, Clone, Default)]
pub struct StepPatch {
    pub state: Option<StepState>,
    pub started_at: Option<Option<String>>,
    pub ended_at: Option<Option<String>>,
    pub wait_ms: Option<i64>,
    pub usage: Option<Option<StepUsage>>,
    pub tool_calls: Option<Option<u32>>,
    pub output: Option<Option<StepOutput>>,
    pub session_id: Option<Option<String>>,
    pub head_sha: Option<Option<String>>,
    pub findings: Option<Option<u32>>,
    pub submitted_at: Option<Option<String>>,
    pub submissions: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrchestratorRunKind {
    Chat,
    Approval,
    Anomaly,
    Errand,
}

impl OrchestratorRunKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Approval => "approval",
            Self::Anomaly => "anomaly",
            Self::Errand => "errand",
        }
    }
}

/// One `claude -p` run of the orchestrator, kept to follow what supervising costs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestratorRun {
    pub kind: OrchestratorRunKind,
    pub model: String,
    pub usage: StepUsage,
    pub turns: u32,
    pub duration_ms: u64,
}

/// A closed step as the usage report counts it, with what it takes from its agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageStep {
    pub agent_id: String,
    pub ticket_ref: String,
    pub title: String,
    pub repo_path: String,
    pub repo_name: String,
    pub is_archived: bool,
    pub brick_id: String,
    pub name: String,
    pub model: String,
    pub started_at: Option<String>,
    pub ended_at: String,
    pub wait_ms: i64,
    pub usage: Option<StepUsage>,
}

/// An orchestrator run as the usage report counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRun {
    pub model: String,
    pub usage: StepUsage,
    pub duration_ms: u64,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewAgent {
    pub ticket_ref: String,
    pub title: String,
    pub repo_path: String,
    pub worktree_path: String,
    pub branch: String,
    pub base_branch: String,
    pub note: Option<String>,
    pub owns_worktree: bool,
    pub mr_url: Option<String>,
    pub channel_id: Option<String>,
    /// The whole workflow; exactly one step is `current`.
    pub steps: Vec<NewStep>,
}

#[derive(Debug, Clone)]
pub struct NewSession {
    pub id: String,
    pub agent_id: String,
    pub group: String,
    pub model: String,
    pub effort: Option<Effort>,
    pub step_id: String,
}

/// A project to add or replace; its memory and setup have their own writers.
#[derive(Debug, Clone)]
pub struct RepoRecord {
    pub name: String,
    pub path: String,
    pub ticket_prefixes: Vec<String>,
    pub base_branch: Option<String>,
}

/// Agents with the name of their project, null when the repository is not a declared project, and their channel.
const SELECT_AGENTS: &str = "SELECT agents.*, repos.name AS repo_name, channels.title AS channel_title, channels.ticket_ref AS channel_ticket_ref
     FROM agents LEFT JOIN repos ON repos.path = agents.repo_path LEFT JOIN channels ON channels.id = agents.channel_id";

#[cfg(test)]
const DEFAULT_MESSAGE_LIMIT: usize = 200;
const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

fn new_id() -> String {
    Uuid::new_v4().to_string()
}

fn insert_steps(
    db: &Connection,
    agent_id: &str,
    steps: &[NewStep],
    first_position: usize,
    stamp: &str,
) -> rusqlite::Result<()> {
    let mut insert = db.prepare(
        "INSERT INTO agent_steps (id, agent_id, position, brick_id, name, model, effort, state, pass, started_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )?;
    for (index, step) in steps.iter().enumerate() {
        let started_at = (step.state == StepState::Current).then_some(stamp);
        insert.execute(params![
            new_id(),
            agent_id,
            first_position + index,
            step.brick_id,
            step.name,
            step.model,
            step.effort.map(Effort::as_str),
            step.state.as_str(),
            step.pass,
            started_at
        ])?;
    }
    Ok(())
}

fn steps_of(db: &Connection, agent_id: &str) -> rusqlite::Result<Vec<StepRecord>> {
    db.prepare("SELECT * FROM agent_steps WHERE agent_id = ? ORDER BY position")?
        .query_map([agent_id], to_step)?
        .collect()
}

fn merge_requests_of(db: &Connection, agent_id: &str) -> rusqlite::Result<Vec<MergeRequestRecord>> {
    db.prepare("SELECT * FROM merge_requests WHERE agent_id = ? ORDER BY created_at, rowid")?
        .query_map([agent_id], to_merge_request)?
        .collect()
}

fn workspaces_of(db: &Connection, agent_id: &str) -> rusqlite::Result<Vec<ExtraWorkspace>> {
    db.prepare("SELECT * FROM agent_workspaces WHERE agent_id = ? ORDER BY created_at, rowid")?
        .query_map([agent_id], |row| {
            Ok(ExtraWorkspace {
                repo_name: row.get("repo_name")?,
                repo_path: row.get("repo_path")?,
                worktree_path: row.get("worktree_path")?,
                branch: row.get("branch")?,
                base_branch: row.get("base_branch")?,
            })
        })?
        .collect()
}

/// A row this version cannot read, such as one a newer version wrote, is left out and logged:
/// failing the whole list would take the board down with it.
fn skip_unreadable<T>(row: rusqlite::Result<T>, kind: &str, id: &str) -> rusqlite::Result<Option<T>> {
    match row {
        Ok(value) => Ok(Some(value)),
        Err(
            error @ (rusqlite::Error::InvalidColumnName(_)
            | rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::FromSqlConversionFailure(..)),
        ) => {
            tracing::warn!(
                "{}",
                tr!(
                    "{kind} {id} illisible, laissé de côté : {error}",
                    "{kind} {id} unreadable, left out: {error}"
                )
            );
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn agent_of(db: &Connection, id: &str) -> rusqlite::Result<Option<AgentRecord>> {
    let steps = steps_of(db, id)?;
    let workspaces = workspaces_of(db, id)?;
    let merge_requests = merge_requests_of(db, id)?;
    db.query_row(&format!("{SELECT_AGENTS} WHERE agents.id = ?"), [id], |row| {
        to_agent(row, steps, workspaces, merge_requests)
    })
    .optional()
}

fn repos_of(db: &Connection) -> rusqlite::Result<Vec<RepoView>> {
    db.prepare("SELECT * FROM repos ORDER BY name")?
        .query_map([], to_repo)?
        .collect()
}

struct StoreInner {
    db: Mutex<Connection>,
    now: Clock,
}

/// The registry. Cheap to clone: every clone reads and writes the same database.
#[derive(Clone)]
pub struct Store(Arc<StoreInner>);

impl Store {
    /// Opens the registry, brought up to date first. A failure leaves it as it was, with its copy.
    pub fn open(path: &Path, now: Clock) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(BUSY_TIMEOUT)?;
        let copy = conversion::copy_before(&db, path)?;
        Self::with_connection(db, now).map_err(|error| match copy {
            None => error,
            Some(copy) => Error::internal(tr!(
                "{error}\nLe registre n'a pas été modifié. Une copie est dans {}.",
                "{error}\nThe registry was not changed. A copy is in {}.",
                copy.display()
            )),
        })
    }

    #[cfg(test)]
    pub fn in_memory(now: Clock) -> Result<Self> {
        Self::with_connection(Connection::open_in_memory()?, now)
    }

    fn with_connection(db: Connection, now: Clock) -> Result<Self> {
        // A daemon replaced by a newer one may still be closing the registry when the next opens it.
        db.busy_timeout(BUSY_TIMEOUT)?;
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
        let transaction = db.unchecked_transaction()?;
        db.execute_batch(SCHEMA)?;
        migrate(&db)?;
        conversion::convert(&db, &iso(now()))?;
        transaction.commit()?;
        Ok(Self(Arc::new(StoreInner {
            db: Mutex::new(db),
            now,
        })))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The time the registry stamps its records with.
    pub fn now(&self) -> DateTime<Utc> {
        (self.0.now)()
    }

    fn stamp(&self) -> String {
        iso(self.now())
    }

    pub fn create_agent(&self, input: &NewAgent) -> Result<AgentRecord> {
        let Some(current) = input.steps.iter().find(|step| step.state == StepState::Current) else {
            return Err(Error::internal(&tr!(
                "un agent démarre sur une étape courante",
                "an agent starts on a current step"
            )));
        };
        let id = new_id();
        let stamp = self.stamp();
        {
            let db = self.db();
            // The agent and its steps go together: an agent without steps is one nobody can move.
            let transaction = db.unchecked_transaction()?;
            db.execute(
                "INSERT INTO agents (id, ticket_ref, title, repo_path, worktree_path, branch, base_branch, step_id, status, step_started_at, note, owns_worktree, channel_id, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'working', ?, ?, ?, ?, ?, ?)",
                params![
                    id,
                    input.ticket_ref,
                    input.title,
                    input.repo_path,
                    input.worktree_path,
                    input.branch,
                    input.base_branch,
                    current.brick_id,
                    stamp,
                    input.note,
                    input.owns_worktree,
                    input.channel_id,
                    stamp,
                    stamp
                ],
            )?;
            insert_steps(&db, &id, &input.steps, 0, &stamp)?;
            if let Some(url) = &input.mr_url {
                db.execute(
                    "INSERT INTO merge_requests (agent_id, url, created_at) VALUES (?, ?, ?)",
                    params![id, url, stamp],
                )?;
            }
            transaction.commit()?;
        }
        self.require_agent(&id)
    }

    pub fn add_workspace(&self, agent_id: &str, workspace: &ExtraWorkspace) -> Result<()> {
        self.db().execute(
            "INSERT INTO agent_workspaces (id, agent_id, repo_name, repo_path, worktree_path, branch, base_branch, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                new_id(),
                agent_id,
                workspace.repo_name,
                workspace.repo_path,
                workspace.worktree_path,
                workspace.branch,
                workspace.base_branch,
                self.stamp()
            ],
        )?;
        Ok(())
    }

    /// Settles the second folder of an agent in a project elsewhere, keeping its rank among them.
    pub fn move_workspace(&self, agent_id: &str, workspace: &ExtraWorkspace) -> Result<()> {
        self.db().execute(
            "UPDATE agent_workspaces SET worktree_path = ?, branch = ?, base_branch = ? WHERE agent_id = ? AND repo_path = ?",
            params![
                workspace.worktree_path,
                workspace.branch,
                workspace.base_branch,
                agent_id,
                workspace.repo_path
            ],
        )?;
        Ok(())
    }

    /// Records the merge requests of an agent it does not know yet; returns the new ones, in order.
    pub fn add_merge_requests(&self, agent_id: &str, urls: &[String]) -> Result<Vec<String>> {
        let stamp = self.stamp();
        let db = self.db();
        let mut added = Vec::new();
        for url in urls {
            let inserted = db.execute(
                "INSERT OR IGNORE INTO merge_requests (agent_id, url, created_at) VALUES (?, ?, ?)",
                params![agent_id, url, stamp],
            )?;
            if inserted > 0 {
                added.push(url.clone());
            }
        }
        Ok(added)
    }

    /// Keeps what the forge said of a merge request, or why it could not be read: then what it
    /// said before stays, the error beside it.
    pub fn save_reading(
        &self,
        agent_id: &str,
        url: &str,
        reading: &std::result::Result<ForgeReading, String>,
    ) -> Result<()> {
        let stamp = self.stamp();
        let db = self.db();
        match reading {
            // A forge still working out whether there is a conflict leaves the last answer in place.
            Ok(reading) => db.execute(
                "UPDATE merge_requests SET title = ?, state = ?, pipeline = ?, head_sha = ?, threads = ?, failed_jobs = ?,
                   target_branch = ?, has_conflicts = COALESCE(?, has_conflicts), reviews = ?,
                   checked_at = ?, read_error = NULL WHERE agent_id = ? AND url = ?",
                params![
                    reading.title,
                    reading.state.as_str(),
                    reading.pipeline.as_str(),
                    reading.head_sha,
                    serde_json::to_string(&reading.threads)?,
                    serde_json::to_string(&reading.failed_jobs)?,
                    reading.target_branch,
                    reading.has_conflicts,
                    serde_json::to_string(&reading.reviews)?,
                    stamp,
                    agent_id,
                    url
                ],
            )?,
            Err(error) => db.execute(
                "UPDATE merge_requests SET checked_at = ?, read_error = ? WHERE agent_id = ? AND url = ?",
                params![stamp, error, agent_id, url],
            )?,
        };
        Ok(())
    }

    /// Remembers that the agent settled a thread at the comment `note_id`, now.
    pub fn record_answer(
        &self,
        agent_id: &str,
        url: &str,
        thread_id: &str,
        note_id: &str,
        is_silent: bool,
    ) -> Result<()> {
        let answer = ThreadAnswer {
            note_id: note_id.to_owned(),
            answered_at: self.stamp(),
            is_silent,
        };
        let db = self.db();
        let answers: String = db.query_row(
            "SELECT answers FROM merge_requests WHERE agent_id = ? AND url = ?",
            params![agent_id, url],
            |row| row.get(0),
        )?;
        let mut answers: BTreeMap<String, ThreadAnswer> = serde_json::from_str(&answers).unwrap_or_default();
        answers.insert(thread_id.to_owned(), answer);
        db.execute(
            "UPDATE merge_requests SET answers = ? WHERE agent_id = ? AND url = ?",
            params![serde_json::to_string(&answers)?, agent_id, url],
        )?;
        Ok(())
    }

    pub fn get_agent(&self, id: &str) -> Result<Option<AgentRecord>> {
        Ok(agent_of(&self.db(), id)?)
    }

    pub fn require_agent(&self, id: &str) -> Result<AgentRecord> {
        self.get_agent(id)?
            .ok_or_else(|| Error::internal(tr!("agent inconnu : {id}", "unknown agent: {id}")))
    }

    /// Agents on the board, oldest first; `include_archived` adds the ones that left it.
    pub fn list_agents(&self, include_archived: bool) -> Result<Vec<AgentRecord>> {
        let filter = if include_archived {
            ""
        } else {
            "WHERE agents.archived_at IS NULL"
        };
        let db = self.db();
        let ids: Vec<String> = db
            .prepare(&format!(
                "SELECT agents.id FROM agents {filter} ORDER BY agents.created_at"
            ))?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut agents = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(agent) = skip_unreadable(agent_of(&db, &id), "agent", &id)? {
                agents.extend(agent);
            }
        }
        Ok(agents)
    }

    /// The folders of all the agents, those of one that can no longer be read included.
    pub fn known_worktrees(&self) -> Result<Vec<String>> {
        let folders = self
            .db()
            .prepare("SELECT worktree_path FROM agents UNION SELECT worktree_path FROM agent_workspaces")?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(folders)
    }

    /// Agents taken off the board, the most recently archived first.
    pub fn list_archived_agents(&self) -> Result<Vec<AgentRecord>> {
        let db = self.db();
        let ids: Vec<String> = db
            .prepare(
                "SELECT agents.id FROM agents WHERE agents.archived_at IS NOT NULL ORDER BY agents.archived_at DESC",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut agents = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(agent) = skip_unreadable(agent_of(&db, &id), "agent", &id)? {
                agents.extend(agent);
            }
        }
        Ok(agents)
    }

    pub fn update_agent(&self, id: &str, patch: AgentPatch) -> Result<AgentRecord> {
        let mut assignments: Vec<&str> = Vec::new();
        let mut values: Vec<Value> = Vec::new();
        let mut set = |column: &'static str, value: Value| {
            assignments.push(column);
            values.push(value);
        };
        let text = |value: Option<String>| value.map_or(Value::Null, Value::Text);
        if let Some(value) = patch.worktree_path {
            set("worktree_path = ?", Value::Text(value));
        }
        if let Some(value) = patch.branch {
            set("branch = ?", Value::Text(value));
        }
        if let Some(value) = patch.base_branch {
            set("base_branch = ?", Value::Text(value));
        }
        if let Some(value) = patch.step_id {
            set("step_id = ?", Value::Text(value));
        }
        if let Some(value) = patch.status {
            set("status = ?", Value::Text(value.as_str().to_owned()));
        }
        if let Some(value) = patch.status_reason {
            set("status_reason = ?", text(value));
        }
        if let Some(value) = patch.step_started_at {
            set("step_started_at = ?", Value::Text(value));
        }
        if let Some(value) = patch.step_wait_ms {
            set("step_wait_ms = ?", Value::Integer(value));
        }
        if let Some(value) = patch.waiting_since {
            set("waiting_since = ?", text(value));
        }
        if let Some(value) = patch.live_session_id {
            set("live_session_id = ?", text(value));
        }
        if let Some(value) = patch.threshold_alerted {
            set("threshold_alerted = ?", Value::Integer(value.into()));
        }
        if let Some(value) = patch.stop_blocks {
            set("stop_blocks = ?", Value::Integer(value.into()));
        }
        if let Some(value) = patch.owns_worktree {
            set("owns_worktree = ?", Value::Integer(value.into()));
        }
        if let Some(value) = patch.archived_at {
            set("archived_at = ?", text(value));
        }
        if let Some(value) = patch.channel_id {
            set("channel_id = ?", text(value));
        }
        set("updated_at = ?", Value::Text(self.stamp()));
        values.push(Value::Text(id.to_owned()));
        self.db().execute(
            &format!("UPDATE agents SET {} WHERE id = ?", assignments.join(", ")),
            params_from_iter(values),
        )?;
        self.require_agent(id)
    }

    pub fn update_step(&self, step_id: &str, patch: StepPatch) -> Result<()> {
        let mut assignments: Vec<&str> = Vec::new();
        let mut values: Vec<Value> = Vec::new();
        let mut set = |column: &'static str, value: Value| {
            assignments.push(column);
            values.push(value);
        };
        let text = |value: Option<String>| value.map_or(Value::Null, Value::Text);
        let count = |value: Option<u64>| {
            value.map_or(Value::Null, |count| {
                Value::Integer(i64::try_from(count).unwrap_or(i64::MAX))
            })
        };
        if let Some(value) = patch.state {
            set("state = ?", Value::Text(value.as_str().to_owned()));
        }
        if let Some(value) = patch.started_at {
            set("started_at = ?", text(value));
        }
        if let Some(value) = patch.ended_at {
            set("ended_at = ?", text(value));
        }
        if let Some(value) = patch.wait_ms {
            set("wait_ms = ?", Value::Integer(value));
        }
        if let Some(value) = patch.submitted_at {
            set("submitted_at = ?", text(value));
        }
        if let Some(value) = patch.submissions {
            set("submissions = ?", Value::Integer(value.into()));
        }
        if let Some(value) = patch.session_id {
            set("session_id = ?", text(value));
        }
        if let Some(value) = patch.head_sha {
            set("head_sha = ?", text(value));
        }
        if let Some(value) = patch.tool_calls {
            set(
                "tool_calls = ?",
                value.map_or(Value::Null, |tool_calls| Value::Integer(tool_calls.into())),
            );
        }
        if let Some(value) = patch.findings {
            set(
                "findings = ?",
                value.map_or(Value::Null, |findings| Value::Integer(findings.into())),
            );
        }
        if let Some(value) = patch.output {
            set(
                "output = ?",
                text(value.map(|output| serde_json::to_string(&output)).transpose()?),
            );
        }
        if let Some(usage) = patch.usage {
            set("input_tokens = ?", count(usage.map(|usage| usage.input_tokens)));
            set("output_tokens = ?", count(usage.map(|usage| usage.output_tokens)));
            set(
                "cache_read_tokens = ?",
                count(usage.map(|usage| usage.cache_read_tokens)),
            );
            set(
                "cache_write_tokens = ?",
                count(usage.map(|usage| usage.cache_write_tokens)),
            );
        }
        if assignments.is_empty() {
            return Ok(());
        }
        values.push(Value::Text(step_id.to_owned()));
        self.db().execute(
            &format!("UPDATE agent_steps SET {} WHERE id = ?", assignments.join(", ")),
            params_from_iter(values),
        )?;
        Ok(())
    }

    pub fn insert_step_after(&self, agent_id: &str, after_step_id: &str, step: &NewStep) -> Result<()> {
        let db = self.db();
        let transaction = db.unchecked_transaction()?;
        let position: Option<usize> = db
            .query_row(
                "SELECT position FROM agent_steps WHERE id = ? AND agent_id = ?",
                params![after_step_id, agent_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(position) = position else {
            return Err(Error::internal(tr!(
                "étape inconnue : {after_step_id}",
                "unknown step: {after_step_id}"
            )));
        };
        db.execute(
            "UPDATE agent_steps SET position = position + 1 WHERE agent_id = ? AND position > ?",
            params![agent_id, position],
        )?;
        insert_steps(&db, agent_id, std::slice::from_ref(step), position + 1, &self.stamp())?;
        transaction.commit()?;
        Ok(())
    }

    /// Replaces the steps the agent has not started: `dropped` stay in its history as skipped, then
    /// come the new `upcoming` ones.
    pub fn replace_upcoming_steps(&self, agent_id: &str, dropped: &[NewStep], upcoming: &[NewStep]) -> Result<()> {
        let db = self.db();
        // The steps dropped and the ones that replace them go together: a failure leaves the workflow as it was.
        let transaction = db.unchecked_transaction()?;
        db.execute(
            "DELETE FROM agent_steps WHERE agent_id = ? AND state = ?",
            params![agent_id, StepState::Upcoming.as_str()],
        )?;
        let last: i64 = db.query_row(
            "SELECT COALESCE(MAX(position), -1) FROM agent_steps WHERE agent_id = ?",
            [agent_id],
            |row| row.get(0),
        )?;
        let first = usize::try_from(last + 1).unwrap_or(0);
        let steps: Vec<NewStep> = dropped.iter().chain(upcoming).cloned().collect();
        insert_steps(&db, agent_id, &steps, first, &self.stamp())?;
        transaction.commit()?;
        Ok(())
    }

    pub fn create_session(&self, input: &NewSession) -> Result<SessionView> {
        self.db().execute(
            // `role` only exists for databases created before session groups: it has no default there.
            "INSERT INTO sessions (id, agent_id, role, group_id, model, effort, step_id, started_at) VALUES (?, ?, '', ?, ?, ?, ?, ?)",
            params![
                input.id,
                input.agent_id,
                input.group,
                input.model,
                input.effort.map(Effort::as_str),
                input.step_id,
                self.stamp()
            ],
        )?;
        self.get_session(&input.id)?
            .ok_or_else(|| Error::internal(tr!("session inconnue : {}", "unknown session: {}", input.id)))
    }

    /// Makes the agent's sessions unusable for a later step: they belong to a folder it has left.
    pub fn retire_sessions(&self, agent_id: &str) -> Result<()> {
        self.db().execute(
            "UPDATE sessions SET group_id = group_id || ':left' WHERE agent_id = ? AND group_id NOT LIKE '%:left'",
            [agent_id],
        )?;
        Ok(())
    }

    /// The agent's latest session of a group, model and effort: the one a later step of that group
    /// resumes. No effort only matches a session opened without one.
    pub fn find_group_session(
        &self,
        agent_id: &str,
        group: &str,
        model: &str,
        effort: Option<Effort>,
    ) -> Result<Option<SessionView>> {
        Ok(self
            .db()
            .query_row(
                "SELECT * FROM sessions WHERE agent_id = ? AND group_id = ? AND model = ? AND effort IS ? ORDER BY started_at DESC, rowid DESC LIMIT 1",
                params![agent_id, group, model, effort.map(Effort::as_str)],
                to_session,
            )
            .optional()?)
    }

    pub fn end_session(&self, id: &str, outcome: &str) -> Result<()> {
        self.db().execute(
            "UPDATE sessions SET ended_at = ?, outcome = ? WHERE id = ? AND ended_at IS NULL",
            params![self.stamp(), outcome, id],
        )?;
        Ok(())
    }

    pub fn reopen_session(&self, id: &str) -> Result<()> {
        self.db()
            .execute("UPDATE sessions SET ended_at = NULL, outcome = NULL WHERE id = ?", [id])?;
        Ok(())
    }

    pub fn get_session(&self, id: &str) -> Result<Option<SessionView>> {
        Ok(self
            .db()
            .query_row("SELECT * FROM sessions WHERE id = ?", [id], to_session)
            .optional()?)
    }

    pub fn list_sessions(&self, agent_id: &str) -> Result<Vec<SessionView>> {
        let db = self.db();
        let sessions = db
            .prepare("SELECT * FROM sessions WHERE agent_id = ? ORDER BY started_at")?
            .query_map([agent_id], to_session)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(sessions)
    }

    pub fn add_message(
        &self,
        role: MessageRole,
        text: &str,
        agent_id: Option<&str>,
        extras: MessageExtras,
    ) -> Result<ChatMessage> {
        let id = new_id();
        let db = self.db();
        db.execute(
            "INSERT INTO messages (id, role, text, agent_id, kind, card, actions, channel_id, card_id, suggestions, sender, created_at, topic)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, COALESCE(?8, (SELECT channel_id FROM agents WHERE id = ?4)), ?9, ?10, ?11, ?12, ?13)",
            params![
                id,
                role.as_str(),
                text,
                agent_id,
                extras.kind.unwrap_or(MessageKind::Text).as_str(),
                extras.card.map(|card| serde_json::to_string(&card)).transpose()?,
                serde_json::to_string(&extras.actions)?,
                extras.channel_id,
                extras.card_id,
                serde_json::to_string(&extras.suggestions)?,
                extras
                    .sender
                    .map(|sender| serde_json::to_string(&sender))
                    .transpose()?,
                self.stamp(),
                extras.topic.map(|topic| serde_json::to_string(&topic)).transpose()?,
            ],
        )?;
        Ok(db.query_row("SELECT * FROM messages WHERE id = ?", [&id], to_message)?)
    }

    pub fn get_message(&self, id: &str) -> Result<Option<ChatMessage>> {
        Ok(self
            .db()
            .query_row("SELECT * FROM messages WHERE id = ?", [id], to_message)
            .optional()?)
    }

    /// Replaces the buttons of a message, such as one whose proposal the user decided.
    pub fn set_message_actions(&self, id: &str, actions: &[MessageAction]) -> Result<ChatMessage> {
        let db = self.db();
        db.execute(
            "UPDATE messages SET actions = ? WHERE id = ?",
            params![serde_json::to_string(actions)?, id],
        )?;
        Ok(db.query_row("SELECT * FROM messages WHERE id = ?", [id], to_message)?)
    }

    /// Takes messages out of the registry for good, such as a request the user withdrew.
    pub fn delete_messages(&self, ids: &[String]) -> Result<()> {
        let db = self.db();
        for id in ids {
            db.execute("DELETE FROM messages WHERE id = ?", [id])?;
        }
        Ok(())
    }

    pub fn add_orchestrator_run(&self, run: &OrchestratorRun) -> Result<()> {
        self.db().execute(
            "INSERT INTO orchestrator_runs (id, kind, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, turns, duration_ms, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                new_id(),
                run.kind.as_str(),
                run.model,
                run.usage.input_tokens,
                run.usage.output_tokens,
                run.usage.cache_read_tokens,
                run.usage.cache_write_tokens,
                run.turns,
                run.duration_ms,
                self.stamp()
            ],
        )?;
        Ok(())
    }

    /// The steps closed from the ISO date `since` on, all of them without it, oldest first;
    /// those of archived agents included.
    pub fn usage_steps(&self, since: Option<&str>) -> Result<Vec<UsageStep>> {
        let steps = self
            .db()
            .prepare(
                "SELECT agent_steps.*, agents.ticket_ref, agents.title, agents.repo_path, agents.archived_at, repos.name AS repo_name
                 FROM agent_steps JOIN agents ON agents.id = agent_steps.agent_id LEFT JOIN repos ON repos.path = agents.repo_path
                 WHERE agent_steps.state = ? AND agent_steps.ended_at >= ?
                 ORDER BY agent_steps.ended_at, agent_steps.rowid",
            )?
            .query_map(params![StepState::Done.as_str(), since.unwrap_or("")], to_usage_step)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(steps)
    }

    /// The orchestrator's runs recorded from the ISO date `since` on, oldest first.
    pub fn usage_orchestrator_runs(&self, since: Option<&str>) -> Result<Vec<UsageRun>> {
        let runs = self
            .db()
            .prepare("SELECT * FROM orchestrator_runs WHERE created_at >= ? ORDER BY created_at, rowid")?
            .query_map([since.unwrap_or("")], to_usage_run)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(runs)
    }

    /// The latest messages of every thread, oldest first; `after` keeps only those created after that ISO date.
    #[cfg(test)]
    pub fn list_messages(&self, after: Option<&str>) -> Result<Vec<ChatMessage>> {
        let db = self.db();
        let messages = db
            .prepare(
                "SELECT * FROM (SELECT *, rowid AS seq FROM messages WHERE created_at > ? ORDER BY created_at DESC, rowid DESC LIMIT ?)
                 ORDER BY created_at, seq",
            )?
            .query_map(params![after.unwrap_or(""), DEFAULT_MESSAGE_LIMIT], |row| {
                Ok((row.get::<_, String>("id")?, to_message(row)))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut readable = Vec::with_capacity(messages.len());
        for (id, message) in messages {
            readable.extend(skip_unreadable(message, "message", &id)?);
        }
        Ok(readable)
    }

    pub fn add_broadcast(&self, text: &str) -> Result<String> {
        let id = new_id();
        self.db().execute(
            "INSERT INTO broadcasts (id, text, created_at) VALUES (?, ?, ?)",
            params![id, text, self.stamp()],
        )?;
        Ok(id)
    }

    /// Broadcasts emitted after the agent was created and not yet delivered to it; marks them delivered.
    pub fn take_pending_broadcasts(&self, agent_id: &str) -> Result<Vec<String>> {
        let agent = self.require_agent(agent_id)?;
        let db = self.db();
        let pending: Vec<(String, String)> = db
            .prepare(
                "SELECT b.id, b.text FROM broadcasts b
                 WHERE b.created_at >= ? AND NOT EXISTS (SELECT 1 FROM deliveries d WHERE d.broadcast_id = b.id AND d.agent_id = ?)
                 ORDER BY b.created_at",
            )?
            .query_map(params![agent.created_at, agent_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        // All delivered or none: a broadcast marked delivered but never handed over would be lost.
        let transaction = db.unchecked_transaction()?;
        let mut texts = Vec::with_capacity(pending.len());
        for (broadcast_id, text) in pending {
            db.execute(
                "INSERT OR IGNORE INTO deliveries (broadcast_id, agent_id) VALUES (?, ?)",
                params![broadcast_id, agent_id],
            )?;
            texts.push(text);
        }
        transaction.commit()?;
        Ok(texts)
    }

    pub fn list_repos(&self) -> Result<Vec<RepoView>> {
        Ok(repos_of(&self.db())?)
    }

    /// Sets the command that installs a project's dependencies; false when the project is unknown.
    pub fn set_repo_setup(&self, name: &str, setup: Option<&str>) -> Result<bool> {
        Ok(self
            .db()
            .execute("UPDATE repos SET setup = ? WHERE name = ?", params![setup, name])?
            > 0)
    }

    /// Sets the command that runs a project's application.
    pub fn set_repo_preview(&self, name: &str, preview: Option<&str>) -> Result<()> {
        self.db()
            .execute("UPDATE repos SET preview = ? WHERE name = ?", params![preview, name])?;
        Ok(())
    }

    /// Replaces the memory of a project; false when the project is unknown.
    pub fn set_repo_notes(&self, name: &str, notes: &[String]) -> Result<bool> {
        Ok(self.db().execute(
            "UPDATE repos SET notes = ? WHERE name = ?",
            params![serde_json::to_string(notes)?, name],
        )? > 0)
    }

    pub fn get_repo(&self, name: &str) -> Result<Option<RepoView>> {
        Ok(self.list_repos()?.into_iter().find(|repo| repo.name == name))
    }

    /// Adds or replaces a project by name. Its memory and setup are left as they are.
    pub fn save_repo(&self, repo: &RepoRecord) -> Result<RepoView> {
        let prefixes: Vec<String> = repo
            .ticket_prefixes
            .iter()
            .map(|prefix| prefix.to_uppercase())
            .collect();
        {
            let db = self.db();
            // A project renamed in place keeps its memory and setup: its row takes the new name,
            // unless that name is already another row's, which then wins.
            let transaction = db.unchecked_transaction()?;
            db.execute(
                "UPDATE repos SET name = ?2 WHERE path = ?1 AND name <> ?2
                 AND NOT EXISTS (SELECT 1 FROM repos WHERE name = ?2)",
                params![repo.path, repo.name],
            )?;
            db.execute(
                "DELETE FROM repos WHERE path = ? AND name <> ?",
                params![repo.path, repo.name],
            )?;
            db.execute(
                "INSERT INTO repos (name, path, ticket_prefixes, base_branch, created_at) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(name) DO UPDATE SET path = excluded.path, ticket_prefixes = excluded.ticket_prefixes, base_branch = excluded.base_branch",
                params![repo.name, repo.path, serde_json::to_string(&prefixes)?, repo.base_branch, self.stamp()],
            )?;
            transaction.commit()?;
        }
        self.get_repo(&repo.name)?.ok_or_else(|| {
            Error::internal(tr!(
                "projet introuvable après enregistrement : {}",
                "project not found after it was recorded: {}",
                repo.name
            ))
        })
    }

    pub fn remove_repo(&self, name: &str) -> Result<bool> {
        Ok(self.db().execute("DELETE FROM repos WHERE name = ?", [name])? > 0)
    }

    pub fn get_value(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row("SELECT value FROM kv WHERE key = ?", [key], |row| row.get(0))
            .optional()?)
    }

    pub fn delete_value(&self, key: &str) -> Result<()> {
        self.db().execute("DELETE FROM kv WHERE key = ?", [key])?;
        Ok(())
    }

    pub fn set_value(&self, key: &str, value: &str) -> Result<()> {
        self.db().execute(
            "INSERT INTO kv (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}
