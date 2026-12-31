// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cards of the registry and the threads whose messages show them.

use rusqlite::{OptionalExtension, Row, params};

use crate::contract::{CardContent, CardKind, CardState, CardView, ChatMessage};
use crate::error::{Error, Result};
use crate::language::tr;

use super::rows::{invalid, json_column, to_message};
use super::{Store, new_id, skip_unreadable};

#[derive(Debug, Clone)]
pub struct NewCard {
    pub channel_id: Option<String>,
    pub agent_id: Option<String>,
    pub kind: CardKind,
    pub content: CardContent,
}

fn to_card(row: &Row<'_>) -> rusqlite::Result<CardView> {
    let kind: String = row.get("kind")?;
    let state: String = row.get("state")?;
    let content: String = row.get("content")?;
    Ok(CardView {
        id: row.get("id")?,
        channel_id: row.get("channel_id")?,
        agent_id: row.get("agent_id")?,
        kind: CardKind::parse(&kind).ok_or_else(|| invalid("kind", &kind))?,
        state: CardState::parse(&state).ok_or_else(|| invalid("state", &state))?,
        content: json_column("content", &content)?,
        answer: row.get("answer")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

impl Store {
    pub fn add_card(&self, card: &NewCard) -> Result<CardView> {
        let id = new_id();
        let stamp = self.stamp();
        self.db().execute(
            "INSERT INTO cards (id, channel_id, agent_id, kind, state, content, created_at, updated_at) VALUES (?, ?, ?, ?, 'open', ?, ?, ?)",
            params![
                id,
                card.channel_id,
                card.agent_id,
                card.kind.as_str(),
                serde_json::to_string(&card.content)?,
                stamp,
                stamp
            ],
        )?;
        self.require_card(&id)
    }

    pub fn get_card(&self, id: &str) -> Result<Option<CardView>> {
        Ok(self
            .db()
            .query_row("SELECT * FROM cards WHERE id = ?", [id], to_card)
            .optional()?)
    }

    pub fn require_card(&self, id: &str) -> Result<CardView> {
        self.get_card(id)?
            .ok_or_else(|| Error::refusal(tr!("carte inconnue : {id}", "unknown card: {id}")))
    }

    pub fn set_card_content(&self, id: &str, content: &CardContent) -> Result<CardView> {
        self.db().execute(
            "UPDATE cards SET content = ?, updated_at = ? WHERE id = ?",
            params![serde_json::to_string(content)?, self.stamp(), id],
        )?;
        self.require_card(id)
    }

    /// Moves a card on; `answer` is what the master said, kept as it was when none.
    pub fn set_card_state(&self, id: &str, state: CardState, answer: Option<&str>) -> Result<CardView> {
        self.db().execute(
            "UPDATE cards SET state = ?, answer = COALESCE(?, answer), updated_at = ? WHERE id = ?",
            params![state.as_str(), answer, self.stamp(), id],
        )?;
        self.require_card(id)
    }

    /// The open cards, oldest first.
    pub fn open_cards(&self) -> Result<Vec<CardView>> {
        let cards = self
            .db()
            .prepare("SELECT * FROM cards WHERE state = 'open' ORDER BY rowid")?
            .query_map([], to_card)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(cards)
    }

    /// The open card of an agent of this kind: what is asked again updates it instead of adding one.
    pub fn open_card_of(&self, agent_id: &str, kind: CardKind) -> Result<Option<CardView>> {
        Ok(self
            .db()
            .query_row(
                "SELECT * FROM cards WHERE agent_id = ? AND kind = ? AND state = 'open' ORDER BY rowid DESC LIMIT 1",
                params![agent_id, kind.as_str()],
                to_card,
            )
            .optional()?)
    }

    /// When the master last wrote anywhere, none when he never did.
    pub fn last_master_message_at(&self) -> Result<Option<String>> {
        Ok(self.db().query_row(
            "SELECT MAX(created_at) FROM messages WHERE role = 'user' AND sender IS NULL",
            [],
            |row| row.get(0),
        )?)
    }

    /// A page of a thread, oldest message first, and whether older ones are left. The main thread
    /// has no channel; `before` is the oldest message already loaded; `after` an ISO date.
    pub fn list_thread(
        &self,
        channel_id: Option<&str>,
        before: Option<&str>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ChatMessage>, bool)> {
        let db = self.db();
        let mut rows = db
            .prepare(
                "SELECT * FROM messages
                 WHERE channel_id IS ?1 AND created_at > ?2
                   AND (?3 IS NULL OR rowid < (SELECT rowid FROM messages WHERE id = ?3))
                 ORDER BY rowid DESC LIMIT ?4",
            )?
            .query_map(params![channel_id, after.unwrap_or(""), before, limit + 1], |row| {
                Ok((row.get::<_, String>("id")?, to_message(row)))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let has_more = rows.len() > limit;
        rows.truncate(limit);
        rows.reverse();
        let mut messages = Vec::with_capacity(rows.len());
        for (id, message) in rows {
            messages.extend(skip_unreadable(message, "message", &id)?);
        }
        Ok((messages, has_more))
    }

    /// The cards these messages show.
    pub fn cards_of(&self, messages: &[ChatMessage]) -> Result<Vec<CardView>> {
        let mut cards: Vec<CardView> = Vec::new();
        for id in messages.iter().filter_map(|message| message.card_id.as_deref()) {
            if !cards.iter().any(|card| card.id == id) {
                cards.extend(self.get_card(id)?);
            }
        }
        Ok(cards)
    }
}
