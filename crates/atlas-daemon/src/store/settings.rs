// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The settings of the registry, by scope, and the changes that can be undone.

use rusqlite::{OptionalExtension, params};

use crate::error::Result;

use super::{Store, new_id};

/// A value a setting took, and the one it had: what undoing it goes back to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingChange {
    pub id: String,
    pub scope: String,
    pub key: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub is_undone: bool,
}

impl Store {
    pub fn get_setting(&self, scope: &str, key: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT value FROM settings WHERE scope = ? AND key = ?",
                params![scope, key],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Every value set, as (scope, key, value).
    pub fn list_settings(&self) -> Result<Vec<(String, String, String)>> {
        let settings = self
            .db()
            .prepare("SELECT scope, key, value FROM settings ORDER BY scope, key")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(settings)
    }

    /// Sets a value, or takes it out with none, and keeps what it replaced.
    pub fn set_setting(&self, scope: &str, key: &str, value: Option<&str>) -> Result<SettingChange> {
        let before = self.get_setting(scope, key)?;
        let id = new_id();
        let db = self.db();
        let transaction = db.unchecked_transaction()?;
        match value {
            Some(value) => db.execute(
                "INSERT INTO settings (scope, key, value) VALUES (?, ?, ?)
                 ON CONFLICT(scope, key) DO UPDATE SET value = excluded.value",
                params![scope, key, value],
            )?,
            None => db.execute("DELETE FROM settings WHERE scope = ? AND key = ?", params![scope, key])?,
        };
        db.execute(
            "INSERT INTO setting_changes (id, scope, key, before, after, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            params![id, scope, key, before, value, self.stamp()],
        )?;
        transaction.commit()?;
        Ok(SettingChange {
            id,
            scope: scope.to_owned(),
            key: key.to_owned(),
            before,
            after: value.map(str::to_owned),
            is_undone: false,
        })
    }

    pub fn get_setting_change(&self, id: &str) -> Result<Option<SettingChange>> {
        Ok(self
            .db()
            .query_row("SELECT * FROM setting_changes WHERE id = ?", [id], |row| {
                Ok(SettingChange {
                    id: row.get("id")?,
                    scope: row.get("scope")?,
                    key: row.get("key")?,
                    before: row.get("before")?,
                    after: row.get("after")?,
                    is_undone: row.get("is_undone")?,
                })
            })
            .optional()?)
    }

    pub fn mark_setting_undone(&self, id: &str) -> Result<()> {
        self.db()
            .execute("UPDATE setting_changes SET is_undone = 1 WHERE id = ?", [id])?;
        Ok(())
    }
}
