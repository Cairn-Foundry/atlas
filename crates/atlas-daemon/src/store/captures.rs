// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pictures the agents took of the screens they change. The pictures are files of the agent;
//! the registry keeps what they show.

use rusqlite::params;

use crate::contract::CaptureMoment;
use crate::error::Result;

use super::rows::invalid;
use super::{Store, new_id};

/// One picture by screen and by moment: a new one takes the place of the one before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureRecord {
    pub screen: String,
    pub moment: CaptureMoment,
    pub caption: String,
    /// Name of its file, in the folder of the captures of the agent.
    pub file: String,
}

impl Store {
    /// The captures of an agent, the screen shown first coming first.
    pub fn captures(&self, agent_id: &str) -> Result<Vec<CaptureRecord>> {
        let captures = self
            .db()
            .prepare("SELECT * FROM captures WHERE agent_id = ? ORDER BY rowid")?
            .query_map([agent_id], |row| {
                let moment: String = row.get("moment")?;
                Ok(CaptureRecord {
                    screen: row.get("screen")?,
                    moment: CaptureMoment::parse(&moment).ok_or_else(|| invalid("moment", &moment))?,
                    caption: row.get("caption")?,
                    file: row.get("file")?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(captures)
    }

    pub fn forget_captures(&self, agent_id: &str) -> Result<()> {
        self.db()
            .execute("DELETE FROM captures WHERE agent_id = ?", [agent_id])?;
        Ok(())
    }

    pub fn save_capture(&self, agent_id: &str, capture: &CaptureRecord) -> Result<()> {
        self.db().execute(
            "INSERT INTO captures (id, agent_id, screen, moment, caption, file) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (agent_id, screen, moment) DO UPDATE SET caption = excluded.caption, file = excluded.file",
            params![
                new_id(),
                agent_id,
                capture.screen,
                capture.moment.as_str(),
                capture.caption,
                capture.file
            ],
        )?;
        Ok(())
    }
}
