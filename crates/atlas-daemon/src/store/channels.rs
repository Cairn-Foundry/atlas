// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The channels of the registry, with what was decided in them and the launches that wait.

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

use crate::contract::{ChannelKind, DecisionAuthor, DecisionView, LaunchCondition, PlannedLaunchView};
use crate::error::{Error, Result};
use crate::language::tr;

use super::rows::{invalid, json_column};
use super::{Store, agent_of, new_id, skip_unreadable};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRecord {
    pub id: String,
    pub kind: ChannelKind,
    pub title: String,
    /// The master picked the name: nothing changes it any more.
    pub is_title_chosen: bool,
    /// The main repository of its work, none for a subject that has none yet.
    pub repo_path: Option<String>,
    /// Name of the declared project at `repo_path`.
    pub project: Option<String>,
    pub ticket_ref: Option<String>,
    pub summary: Option<String>,
    /// The tracker or forge the subject comes from, none when it comes from the master.
    pub origin: Option<String>,
    /// The Claude Code session that holds its discussion, none until it is spoken to.
    pub session_id: Option<String>,
    pub context_tokens: u64,
    pub active_at: String,
    pub archived_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct NewChannel {
    pub kind: ChannelKind,
    pub title: String,
    pub is_title_chosen: bool,
    pub repo_path: Option<String>,
    pub ticket_ref: Option<String>,
    pub origin: Option<String>,
}

/// What changes on a channel; a field left at none keeps its value.
#[derive(Debug, Clone, Default)]
pub struct ChannelPatch {
    pub title: Option<String>,
    pub is_title_chosen: Option<bool>,
    pub repo_path: Option<Option<String>>,
    pub ticket_ref: Option<Option<String>>,
    pub origin: Option<Option<String>>,
    pub summary: Option<Option<String>>,
    pub session_id: Option<Option<String>>,
    pub context_tokens: Option<u64>,
    pub active_at: Option<String>,
    pub archived_at: Option<Option<String>>,
}

#[derive(Debug, Clone)]
pub struct NewDecision<'a> {
    pub channel_id: &'a str,
    pub agent_id: Option<&'a str>,
    pub author: DecisionAuthor,
    pub subject: &'a str,
    pub choice: &'a str,
    pub reason: Option<&'a str>,
}

/// A launch that waits for its conditions, with what launches it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedLaunch {
    pub view: PlannedLaunchView,
    /// The `CreateAgentInput` as it was asked, in JSON.
    pub input: String,
}

const SELECT_CHANNELS: &str =
    "SELECT channels.*, repos.name AS project FROM channels LEFT JOIN repos ON repos.path = channels.repo_path";

fn to_channel(row: &Row<'_>) -> rusqlite::Result<ChannelRecord> {
    let kind: String = row.get("kind")?;
    Ok(ChannelRecord {
        id: row.get("id")?,
        kind: ChannelKind::parse(&kind).ok_or_else(|| invalid("kind", &kind))?,
        title: row.get("title")?,
        is_title_chosen: row.get("is_title_chosen")?,
        repo_path: row.get("repo_path")?,
        project: row.get("project")?,
        ticket_ref: row.get("ticket_ref")?,
        summary: row.get("summary")?,
        origin: row.get("origin")?,
        session_id: row.get("session_id")?,
        context_tokens: row.get("context_tokens")?,
        active_at: row.get("active_at")?,
        archived_at: row.get("archived_at")?,
        created_at: row.get("created_at")?,
    })
}

fn to_decision(row: &Row<'_>) -> rusqlite::Result<DecisionView> {
    let author: String = row.get("author")?;
    Ok(DecisionView {
        id: row.get("id")?,
        channel_id: row.get("channel_id")?,
        agent_id: row.get("agent_id")?,
        author: DecisionAuthor::parse(&author).ok_or_else(|| invalid("author", &author))?,
        subject: row.get("subject")?,
        choice: row.get("choice")?,
        reason: row.get("reason")?,
        correction: row.get("correction")?,
        created_at: row.get("created_at")?,
    })
}

fn to_launch(row: &Row<'_>) -> rusqlite::Result<PlannedLaunch> {
    let conditions: String = row.get("conditions")?;
    Ok(PlannedLaunch {
        view: PlannedLaunchView {
            id: row.get("id")?,
            channel_id: row.get("channel_id")?,
            title: row.get("title")?,
            conditions: json_column("conditions", &conditions)?,
            problem: row.get("problem")?,
            created_at: row.get("created_at")?,
        },
        input: row.get("input")?,
    })
}

pub(super) fn insert_channel(db: &Connection, id: &str, channel: &NewChannel, stamp: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO channels (id, kind, title, is_title_chosen, repo_path, ticket_ref, origin, active_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            id,
            channel.kind.as_str(),
            channel.title,
            channel.is_title_chosen,
            channel.repo_path,
            channel.ticket_ref,
            channel.origin,
            stamp,
            stamp
        ],
    )?;
    Ok(())
}

impl Store {
    pub fn create_channel(&self, channel: &NewChannel) -> Result<ChannelRecord> {
        let id = new_id();
        insert_channel(&self.db(), &id, channel, &self.stamp())?;
        self.require_channel(&id)
    }

    pub fn get_channel(&self, id: &str) -> Result<Option<ChannelRecord>> {
        Ok(self
            .db()
            .query_row(&format!("{SELECT_CHANNELS} WHERE channels.id = ?"), [id], to_channel)
            .optional()?)
    }

    pub fn require_channel(&self, id: &str) -> Result<ChannelRecord> {
        self.get_channel(id)?
            .ok_or_else(|| Error::refusal(tr!("channel inconnu : {id}", "unknown channel: {id}")))
    }

    /// The channels that are open, or the archived ones, the latest active first.
    pub fn list_channels(&self, is_archived: bool) -> Result<Vec<ChannelRecord>> {
        let filter = if is_archived { "IS NOT NULL" } else { "IS NULL" };
        let channels = self
            .db()
            .prepare(&format!(
                "{SELECT_CHANNELS} WHERE channels.archived_at {filter} ORDER BY channels.kind, channels.active_at DESC, channels.rowid DESC"
            ))?
            .query_map([], to_channel)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(channels)
    }

    /// The permanent channel of the project at `repo_path`.
    pub fn upkeep_channel(&self, repo_path: &str) -> Result<Option<ChannelRecord>> {
        Ok(self
            .db()
            .query_row(
                &format!("{SELECT_CHANNELS} WHERE channels.kind = 'upkeep' AND channels.repo_path = ?"),
                [repo_path],
                to_channel,
            )
            .optional()?)
    }

    pub fn update_channel(&self, id: &str, patch: ChannelPatch) -> Result<ChannelRecord> {
        let mut assignments: Vec<&str> = Vec::new();
        let mut values: Vec<Value> = Vec::new();
        let mut set = |column: &'static str, value: Value| {
            assignments.push(column);
            values.push(value);
        };
        let text = |value: Option<String>| value.map_or(Value::Null, Value::Text);
        if let Some(value) = patch.title {
            set("title = ?", Value::Text(value));
        }
        if let Some(value) = patch.is_title_chosen {
            set("is_title_chosen = ?", Value::Integer(value.into()));
        }
        if let Some(value) = patch.repo_path {
            set("repo_path = ?", text(value));
        }
        if let Some(value) = patch.ticket_ref {
            set("ticket_ref = ?", text(value));
        }
        if let Some(value) = patch.origin {
            set("origin = ?", text(value));
        }
        if let Some(value) = patch.summary {
            set("summary = ?", text(value));
        }
        if let Some(value) = patch.session_id {
            set("session_id = ?", text(value));
        }
        if let Some(value) = patch.context_tokens {
            set(
                "context_tokens = ?",
                Value::Integer(i64::try_from(value).unwrap_or(i64::MAX)),
            );
        }
        if let Some(value) = patch.active_at {
            set("active_at = ?", Value::Text(value));
        }
        if let Some(value) = patch.archived_at {
            set("archived_at = ?", text(value));
        }
        if !assignments.is_empty() {
            values.push(Value::Text(id.to_owned()));
            self.db().execute(
                &format!("UPDATE channels SET {} WHERE id = ?", assignments.join(", ")),
                params_from_iter(values),
            )?;
        }
        self.require_channel(id)
    }

    /// Takes a channel out of the registry with its thread. Its agents stay, archived and without a
    /// channel, for what they consumed is still counted.
    pub fn delete_channel(&self, id: &str) -> Result<()> {
        let stamp = self.stamp();
        let db = self.db();
        let transaction = db.unchecked_transaction()?;
        db.execute(
            "UPDATE agents SET channel_id = NULL, archived_at = COALESCE(archived_at, ?) WHERE channel_id = ?",
            params![stamp, id],
        )?;
        for table in ["messages", "cards", "decisions", "planned_launches"] {
            db.execute(&format!("DELETE FROM {table} WHERE channel_id = ?"), [id])?;
        }
        db.execute("DELETE FROM settings WHERE scope = ?", [format!("channel:{id}")])?;
        db.execute("DELETE FROM channels WHERE id = ?", [id])?;
        transaction.commit()?;
        Ok(())
    }

    /// The agents of a channel, those taken off the board included, oldest first.
    pub fn channel_agents(&self, channel_id: &str) -> Result<Vec<super::AgentRecord>> {
        let db = self.db();
        let ids: Vec<String> = db
            .prepare("SELECT id FROM agents WHERE channel_id = ? ORDER BY created_at, rowid")?
            .query_map([channel_id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut agents = Vec::with_capacity(ids.len());
        for id in ids {
            agents.extend(skip_unreadable(agent_of(&db, &id), "agent", &id)?.flatten());
        }
        Ok(agents)
    }

    pub fn add_decision(&self, decision: &NewDecision<'_>) -> Result<DecisionView> {
        let id = new_id();
        let db = self.db();
        db.execute(
            "INSERT INTO decisions (id, channel_id, agent_id, author, subject, choice, reason, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                id,
                decision.channel_id,
                decision.agent_id,
                decision.author.as_str(),
                decision.subject,
                decision.choice,
                decision.reason,
                self.stamp()
            ],
        )?;
        Ok(db.query_row("SELECT * FROM decisions WHERE id = ?", [&id], to_decision)?)
    }

    pub fn get_decision(&self, id: &str) -> Result<Option<DecisionView>> {
        Ok(self
            .db()
            .query_row("SELECT * FROM decisions WHERE id = ?", [id], to_decision)
            .optional()?)
    }

    pub fn correct_decision(&self, id: &str, correction: &str) -> Result<()> {
        self.db().execute(
            "UPDATE decisions SET correction = ? WHERE id = ?",
            params![correction, id],
        )?;
        Ok(())
    }

    pub fn list_decisions(&self, channel_id: &str) -> Result<Vec<DecisionView>> {
        let decisions = self
            .db()
            .prepare("SELECT * FROM decisions WHERE channel_id = ? ORDER BY rowid")?
            .query_map([channel_id], to_decision)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(decisions)
    }

    pub fn add_launch(
        &self,
        channel_id: &str,
        title: &str,
        input: &str,
        conditions: &[LaunchCondition],
    ) -> Result<PlannedLaunch> {
        let id = new_id();
        let db = self.db();
        db.execute(
            "INSERT INTO planned_launches (id, channel_id, title, input, conditions, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            params![id, channel_id, title, input, serde_json::to_string(conditions)?, self.stamp()],
        )?;
        Ok(db.query_row("SELECT * FROM planned_launches WHERE id = ?", [&id], to_launch)?)
    }

    pub fn get_launch(&self, id: &str) -> Result<Option<PlannedLaunch>> {
        Ok(self
            .db()
            .query_row("SELECT * FROM planned_launches WHERE id = ?", [id], to_launch)
            .optional()?)
    }

    /// The launches that wait, oldest first.
    pub fn list_launches(&self) -> Result<Vec<PlannedLaunch>> {
        let launches = self
            .db()
            .prepare("SELECT * FROM planned_launches ORDER BY rowid")?
            .query_map([], to_launch)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(launches)
    }

    pub fn update_launch(&self, id: &str, conditions: &[LaunchCondition], problem: Option<&str>) -> Result<()> {
        self.db().execute(
            "UPDATE planned_launches SET conditions = ?, problem = ? WHERE id = ?",
            params![serde_json::to_string(conditions)?, problem, id],
        )?;
        Ok(())
    }

    /// Whether the launch was still there: of two ticks that find it ready, one launches it.
    pub fn take_launch(&self, id: &str) -> Result<bool> {
        Ok(self.db().execute("DELETE FROM planned_launches WHERE id = ?", [id])? > 0)
    }
}
