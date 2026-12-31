// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The habits of the registry: the words of the master, and the moments Atlas watches for them.

use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::contract::{DayPoint, HabitState};
use crate::error::{Error, Result};
use crate::language::tr;

use super::rows::json_column;
use super::{Store, new_id};

/// Something that happens to an agent or to one of its merge requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HabitEvent {
    PipelineFailed,
    Merged,
    Commented,
    Opened,
    /// A work that opens no merge request is over.
    Finished,
}

/// The hours and the days a moment is kept to; empty for all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HabitWindow {
    /// `HH:MM`, both ends included.
    pub from: Option<String>,
    pub to: Option<String>,
    /// From 1 for Monday to 7 for Sunday.
    pub days: Vec<u8>,
}

/// When a habit applies. The times are those of the clock of the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum HabitMoment {
    /// At `HH:MM`, every day or on the days given, from 1 for Monday to 7 for Sunday.
    Daily {
        time: String,
        #[serde(default)]
        days: Vec<u8>,
    },
    /// At `HH:MM` on that day of each month, its last one when the month is shorter.
    Monthly { time: String, day: u8 },
    Every {
        minutes: u32,
        #[serde(flatten)]
        window: HabitWindow,
    },
    /// Once, at an ISO date.
    Date { at: String },
    /// What happens outside the window is told when it opens.
    Event {
        event: HabitEvent,
        #[serde(flatten)]
        window: HabitWindow,
    },
}

/// What a habit says, written whole each time it changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HabitContent {
    pub text: String,
    pub state: HabitState,
    pub moments: Vec<HabitMoment>,
    pub action: Option<String>,
    /// What else must hold, checked by the session when the moment comes.
    pub condition: Option<String>,
    pub exception: Option<String>,
    pub repo_path: Option<String>,
    pub problem: Option<String>,
    pub next_at: Option<String>,
    /// The events that happened since it last applied, as a session reads them.
    pub occurrences: Vec<String>,
    /// Its first and last days, `YYYY-MM-DD`, when it does not last for good.
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub until: Option<String>,
    /// The Python that checks it: no session is woken unless it has something to tell.
    #[serde(default)]
    pub script: Option<String>,
    /// What the script keeps from one run to the next.
    #[serde(default)]
    pub script_memory: Option<serde_json::Value>,
    /// How many of its last runs failed in a row.
    #[serde(default)]
    pub script_failures: u8,
    #[serde(default)]
    pub last_run_at: Option<String>,
    /// Which point of the day it is, none for a habit of the master.
    #[serde(default)]
    pub point: Option<DayPoint>,
}

impl HabitContent {
    pub fn new(text: String, state: HabitState) -> Self {
        Self {
            text,
            state,
            moments: Vec::new(),
            action: None,
            condition: None,
            exception: None,
            repo_path: None,
            problem: None,
            next_at: None,
            occurrences: Vec::new(),
            since: None,
            until: None,
            script: None,
            script_memory: None,
            script_failures: 0,
            last_run_at: None,
            point: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HabitRecord {
    pub id: String,
    pub content: HabitContent,
}

fn to_habit(row: &Row<'_>) -> rusqlite::Result<HabitRecord> {
    let content: String = row.get("content")?;
    Ok(HabitRecord {
        id: row.get("id")?,
        content: json_column("content", &content)?,
    })
}

impl Store {
    pub fn add_habit(&self, content: HabitContent) -> Result<HabitRecord> {
        let id = new_id();
        self.db().execute(
            "INSERT INTO habits (id, content, created_at) VALUES (?, ?, ?)",
            params![id, serde_json::to_string(&content)?, self.stamp()],
        )?;
        Ok(HabitRecord { id, content })
    }

    pub fn get_habit(&self, id: &str) -> Result<Option<HabitRecord>> {
        Ok(self
            .db()
            .query_row("SELECT * FROM habits WHERE id = ?", [id], to_habit)
            .optional()?)
    }

    pub fn require_habit(&self, id: &str) -> Result<HabitRecord> {
        self.get_habit(id)?
            .ok_or_else(|| Error::refusal(tr!("habitude inconnue : {id}", "unknown habit: {id}")))
    }

    pub fn save_habit(&self, habit: &HabitRecord) -> Result<()> {
        self.db().execute(
            "UPDATE habits SET content = ? WHERE id = ?",
            params![serde_json::to_string(&habit.content)?, habit.id],
        )?;
        Ok(())
    }

    pub fn delete_habit(&self, id: &str) -> Result<()> {
        self.db().execute("DELETE FROM habits WHERE id = ?", [id])?;
        Ok(())
    }

    /// Every habit, oldest first.
    pub fn list_habits(&self) -> Result<Vec<HabitRecord>> {
        let habits = self
            .db()
            .prepare("SELECT * FROM habits ORDER BY rowid")?
            .query_map([], to_habit)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(habits)
    }
}
