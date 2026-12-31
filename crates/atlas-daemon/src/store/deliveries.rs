// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Atlas keeps of a merge request besides what its forge says: its risk and the approvals.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::contract::{DeliveryKind, Verdict};
use crate::error::Result;
use crate::risk::Assessment;

use super::Store;
use super::rows::json_column;

/// Written whole each time it changes. What names a commit no longer holds once another is pushed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeliveryContent {
    /// The commit the assessment is about.
    pub assessed_sha: Option<String>,
    pub assessment: Option<Assessment>,
    pub kind: Option<DeliveryKind>,
    pub approved_sha: Option<String>,
    pub is_approved_by_atlas: bool,
    /// The commit the user approved on the forge too.
    pub forge_approved_sha: Option<String>,
    /// The commit Atlas would have approved.
    pub suggested_sha: Option<String>,
    /// For each commit Atlas would have approved, whether the user decided the same.
    pub agreements: BTreeMap<String, bool>,
    /// The failed pipelines and the comments its agent, or the user, was already told of.
    pub handed_over: BTreeSet<String>,
    /// Someone else's, given to the user: none for one an agent opened.
    pub assignment: Option<Assignment>,
    pub settled: Option<SettledCommit>,
    /// What the user last said on the forge of someone else's, and the commit it was about.
    pub answered: Option<(String, Verdict)>,
    /// The commit whose findings were posted on the forge.
    pub published_sha: Option<String>,
    /// What the user chose for this merge, none as long as the settings say it.
    pub deletes_branch: Option<bool>,
    pub squashes: Option<bool>,
    /// Set while the user leaves it to a colleague: what one does after that date is an answer.
    pub awaiting_since: Option<String>,
}

/// The commit a merge request was at once a step of its agent ended: another one was pushed outside
/// of any step, and its review did not read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettledCommit {
    pub step_id: String,
    pub sha: String,
}

/// Where Atlas stands in the review of a merge request given to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Assignment {
    pub author: String,
    /// His review is waited for; false when he is only its assignee.
    #[serde(default)]
    pub is_reviewer: bool,
    /// The last commit a review was asked for, whatever became of it: never asked twice.
    pub reviewed_sha: String,
    /// A later commit, and when Atlas first saw it.
    pub pushed: Option<(String, String)>,
}

impl Store {
    pub fn delivery(&self, agent_id: &str, url: &str) -> Result<DeliveryContent> {
        Ok(self
            .db()
            .query_row(
                "SELECT content FROM merge_request_decisions WHERE agent_id = ? AND url = ?",
                [agent_id, url],
                |row| {
                    let content: String = row.get("content")?;
                    json_column("content", &content)
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    pub fn save_delivery(&self, agent_id: &str, url: &str, content: &DeliveryContent) -> Result<()> {
        self.db().execute(
            "INSERT INTO merge_request_decisions (agent_id, url, content) VALUES (?, ?, ?)
             ON CONFLICT (agent_id, url) DO UPDATE SET content = excluded.content",
            params![agent_id, url, serde_json::to_string(content)?],
        )?;
        Ok(())
    }

    /// Every merge request, delivered ones included.
    pub fn list_deliveries(&self) -> Result<Vec<DeliveryContent>> {
        let contents = self
            .db()
            .prepare("SELECT content FROM merge_request_decisions")?
            .query_map([], |row| {
                let content: String = row.get("content")?;
                json_column("content", &content)
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(contents)
    }
}
