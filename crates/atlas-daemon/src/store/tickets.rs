// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Atlas did of the tickets it moves, by their link.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::ticket::Stage;

use super::Store;
use super::rows::json_column;

/// The last stage Atlas brought a ticket to, or tried to; written whole each time it changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketMove {
    pub stage: Stage,
    /// The last status Atlas gave it, in the words of its tracker.
    pub status: Option<String>,
    /// Tries that failed for this stage; none left when it is settled.
    pub failures: u32,
    pub tried_at: String,
}

impl Store {
    pub fn ticket_move(&self, url: &str) -> Result<Option<TicketMove>> {
        Ok(self
            .db()
            .query_row("SELECT content FROM ticket_moves WHERE url = ?", [url], |row| {
                let content: String = row.get("content")?;
                json_column("content", &content)
            })
            .optional()?)
    }

    pub fn save_ticket_move(&self, url: &str, ticket_move: &TicketMove) -> Result<()> {
        self.db().execute(
            "INSERT INTO ticket_moves (url, content) VALUES (?, ?)
             ON CONFLICT (url) DO UPDATE SET content = excluded.content",
            params![url, serde_json::to_string(ticket_move)?],
        )?;
        Ok(())
    }
}
