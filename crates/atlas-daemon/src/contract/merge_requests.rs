// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the merge requests: their forge, their state and their pipeline.

use serde::{Deserialize, Serialize};

/// A forge Atlas reads merge requests from.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Forge {
    Github,
    Gitlab,
}

impl Forge {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Gitlab => "gitlab",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Github, Self::Gitlab]
            .into_iter()
            .find(|forge| forge.as_str() == value)
    }
}

/// Where a merge request stands on its forge.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeRequestState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl MergeRequestState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Draft => "draft",
            Self::Merged => "merged",
            Self::Closed => "closed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Open, Self::Draft, Self::Merged, Self::Closed]
            .into_iter()
            .find(|state| state.as_str() == value)
    }

    /// Merged or closed: nothing more happens on it.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Merged | Self::Closed)
    }
}

/// The checks of the last commit of a merge request, all of them taken together.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PipelineState {
    /// No pipeline for the last commit, or none yet.
    None,
    Running,
    Success,
    Failed,
    Canceled,
}

impl PipelineState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Running => "running",
            Self::Success => "success",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::None, Self::Running, Self::Success, Self::Failed, Self::Canceled]
            .into_iter()
            .find(|state| state.as_str() == value)
    }
}

/// A merge request of an agent, as the board shows it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeRequestView {
    pub url: String,
    /// None for a link of a forge Atlas does not read: it is only shown.
    pub forge: Option<Forge>,
    /// Path of the project on the forge, or the host of a forge Atlas does not read.
    pub project: String,
    pub number: Option<u64>,
    /// What the forge last said, none until Atlas has read it or for a forge it does not read.
    pub title: Option<String>,
    pub state: Option<MergeRequestState>,
    pub pipeline: Option<PipelineState>,
    /// Threads still open that wait for an answer: new ones, or answered ones someone wrote in since.
    pub pending_threads: u32,
    /// Threads still open that the agent answered, with nothing written since.
    pub answered_threads: u32,
    /// ISO date of the last reading, none before the first.
    pub checked_at: Option<String>,
    /// Why the last reading failed (forge tool missing, access refused), none when it worked.
    pub read_error: Option<String>,
}
