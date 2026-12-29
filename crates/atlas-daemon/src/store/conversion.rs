// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bringing a registry made before the channels to them: a copy first, then everything at once or
//! nothing. No text is written here, for the language of the master is not known yet: the service
//! introduces each channel once it is.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};

use crate::contract::ChannelKind;
use crate::error::{Error, Result};
use crate::language::tr;

use super::channels::{NewChannel, insert_channel};
use super::new_id;

/// `PRAGMA user_version` of a registry that has channels.
const CHANNELS_VERSION: i64 = 1;
/// Set by the conversion with its date, until the service has introduced the channels it made.
pub const CONVERTED_KEY: &str = "channels.convertedAt";
const COPY_NAME: &str = "atlas-before-channels.db";

pub(super) fn version(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn has_table(db: &Connection, name: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?)",
        [name],
        |row| row.get(0),
    )
}

/// Copies a registry about to be converted next to it. None when there is nothing to convert. A
/// copy left by an attempt that failed is of the same registry, and is made again.
pub(super) fn copy_before(db: &Connection, path: &Path) -> Result<Option<PathBuf>> {
    if version(db)? >= CHANNELS_VERSION || !has_table(db, "agents")? {
        return Ok(None);
    }
    let copy = path.with_file_name(COPY_NAME);
    if copy.exists() {
        std::fs::remove_file(&copy)?;
    }
    db.execute("VACUUM INTO ?", [copy.to_string_lossy().as_ref()])
        .map_err(|error| {
            Error::internal(tr!(
                "copie du registre avant conversion : {error}",
                "copying the registry before converting it: {error}"
            ))
        })?;
    Ok(Some(copy))
}

/// How many rows the conversion must find again once it is done.
fn counts(db: &Connection) -> rusqlite::Result<[i64; 3]> {
    let count = |table: &str| db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get(0));
    Ok([count("agents")?, count("agent_steps")?, count("merge_requests")?])
}

struct Work {
    id: String,
    title: String,
    ticket_ref: Option<String>,
    repo_path: Option<String>,
    is_active: bool,
}

/// Gives every agent its channel, in the transaction of the caller. A feature becomes the channel
/// of its agents; an agent on its own gets one in its name; a subject with nothing on the board is
/// archived.
pub(super) fn convert(db: &Connection, stamp: &str) -> Result<()> {
    if version(db)? >= CHANNELS_VERSION {
        return Ok(());
    }
    let before = counts(db)?;
    let features: Vec<Work> = db
        .prepare(
            "SELECT id, title, epic_ref,
               (SELECT repo_path FROM agents WHERE feature_id = features.id ORDER BY created_at LIMIT 1) AS repo_path,
               EXISTS (SELECT 1 FROM agents WHERE feature_id = features.id AND archived_at IS NULL) AS is_active
             FROM features ORDER BY created_at, rowid",
        )?
        .query_map([], to_work)?
        .collect::<rusqlite::Result<_>>()?;
    for feature in features {
        add_channel(db, &feature.id, &feature, stamp)?;
        db.execute(
            "UPDATE agents SET channel_id = ? WHERE feature_id = ?",
            params![feature.id, feature.id],
        )?;
    }
    let alone: Vec<Work> = db
        .prepare(
            "SELECT id, title, ticket_ref AS epic_ref, repo_path, archived_at IS NULL AS is_active
             FROM agents WHERE channel_id IS NULL ORDER BY created_at, rowid",
        )?
        .query_map([], to_work)?
        .collect::<rusqlite::Result<_>>()?;
    for agent in alone {
        let channel_id = new_id();
        add_channel(db, &channel_id, &agent, stamp)?;
        db.execute(
            "UPDATE agents SET channel_id = ? WHERE id = ?",
            params![channel_id, agent.id],
        )?;
    }
    empty_the_thread(db)?;
    let is_new = before == [0, 0, 0];
    if !is_new {
        db.execute(
            "INSERT OR REPLACE INTO kv (key, value) VALUES (?, ?)",
            params![CONVERTED_KEY, stamp],
        )?;
    }
    let orphans: i64 = db.query_row("SELECT COUNT(*) FROM agents WHERE channel_id IS NULL", [], |row| {
        row.get(0)
    })?;
    if counts(db)? != before || orphans > 0 {
        return Err(Error::internal(&tr!(
            "conversion en channels : le compte des agents, des étapes ou des MR ne tombe pas juste, rien n'a été changé",
            "conversion to channels: the count of the agents, steps or MRs does not match, nothing was changed"
        )));
    }
    db.execute_batch(&format!("PRAGMA user_version = {CHANNELS_VERSION}"))?;
    Ok(())
}

fn to_work(row: &rusqlite::Row<'_>) -> rusqlite::Result<Work> {
    Ok(Work {
        id: row.get("id")?,
        title: row.get("title")?,
        ticket_ref: row.get("epic_ref")?,
        repo_path: row.get("repo_path")?,
        is_active: row.get("is_active")?,
    })
}

fn add_channel(db: &Connection, id: &str, work: &Work, stamp: &str) -> rusqlite::Result<()> {
    let channel = NewChannel {
        kind: ChannelKind::Topic,
        title: work.title.clone(),
        is_title_chosen: true,
        repo_path: work.repo_path.clone(),
        ticket_ref: work.ticket_ref.clone(),
        origin: None,
    };
    insert_channel(db, id, &channel, stamp)?;
    if !work.is_active {
        db.execute("UPDATE channels SET archived_at = ? WHERE id = ?", params![stamp, id])?;
    }
    Ok(())
}

/// The old conversation goes, except the changes of the catalogue the master has not decided.
fn empty_the_thread(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "DELETE FROM messages WHERE kind != 'catalogue' OR actions IS NULL OR actions NOT LIKE '%\"decision\":null%'
           OR created_at <= COALESCE((SELECT value FROM kv WHERE key = 'orchestrator.clearedAt'), '');
         DELETE FROM kv WHERE key IN ('orchestrator.chatSessionId', 'orchestrator.chatContextTokens', 'orchestrator.clearedAt');",
    )
}
