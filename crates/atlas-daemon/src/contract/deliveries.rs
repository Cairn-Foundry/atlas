// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the deliveries: the open merge requests of the agents, how risky it is
//! to merge them, and what the master reads before he decides.

use serde::{Deserialize, Serialize};

use super::{MergeRequestState, PipelineState};

/// From the safest to the most dangerous.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RiskLevel {
    VeryLow,
    Low,
    Medium,
    High,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryKind {
    Feature,
    Fix,
    Docs,
    Tests,
    Config,
    /// A refactor, an optimisation, or anything else.
    Other,
}

/// An approval holds for the commit it was given on. It stays in Atlas: the forge never hears of it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryApproval {
    Master,
    /// Atlas approved it by itself.
    Atlas,
    /// Atlas would have, and does not as long as the master has not turned it on.
    Suggested,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryView {
    pub agent_id: String,
    pub url: String,
    pub head_sha: Option<String>,
    pub title: String,
    pub project: String,
    pub channel_id: Option<String>,
    pub state: MergeRequestState,
    pub pipeline: PipelineState,
    pub kind: DeliveryKind,
    /// None until its changes were read.
    pub risk: Option<RiskLevel>,
    /// Why it is not lower.
    pub reasons: Vec<String>,
    pub added: u32,
    pub removed: u32,
    /// What must end before it is merged without a look, none when nothing does.
    pub blocker: Option<String>,
    pub approval: Option<DeliveryApproval>,
    /// Set for a merge request of someone else, given to the master: Atlas only reviews it.
    pub assigned: Option<AssignedView>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AssignedView {
    pub author: String,
    pub review: ReviewProgress,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewProgress {
    UnderWay,
    /// The report is about the last commit.
    UpToDate,
    /// Something was pushed since the report.
    Outdated,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    /// Where it was, for a file that moved.
    pub previous_path: Option<String>,
    pub added: u32,
    pub removed: u32,
    /// Its hunks in unified format, none for a file that is binary or too large to show.
    pub patch: Option<String>,
    pub is_test: bool,
}

/// What the agent said of its work, under a title for the master.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeliverySection {
    pub title: String,
    pub text: String,
}

/// Answer of `GET /api/deliveries`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeliveryDetail {
    pub sections: Vec<DeliverySection>,
    pub files: Vec<FileChange>,
}

/// How often the master decided as Atlas would have.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ApprovalRecord {
    pub agreed: u32,
    pub disagreed: u32,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryRef {
    pub agent_id: String,
    pub url: String,
    /// The commit the master has in front of him: what he decides holds for that one only.
    pub head_sha: Option<String>,
}

/// Body of `POST /api/deliveries/approve`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproveDeliveryInput {
    #[serde(flatten)]
    pub delivery: DeliveryRef,
    pub is_approved: bool,
}

/// Body of `POST /api/deliveries/change`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryChangeInput {
    #[serde(flatten)]
    pub delivery: DeliveryRef,
    pub text: String,
}

/// Body of `POST /api/deliveries/merge`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MergeDeliveriesInput {
    pub deliveries: Vec<DeliveryRef>,
}
