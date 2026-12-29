// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of what the factory consumed: tokens and time, added up and broken down.

use serde::{Deserialize, Serialize};

/// Tokens a step consumed, read from the Claude Code transcripts of its sessions.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

impl std::ops::AddAssign for StepUsage {
    fn add_assign(&mut self, other: Self) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
    }
}

/// Tokens and time added up over some closed steps.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTotals {
    pub tokens: StepUsage,
    /// Milliseconds the steps worked, their wait for the master excluded.
    pub active_ms: u64,
    /// Milliseconds spent waiting for the master.
    pub wait_ms: u64,
    /// Distinct agents the steps belong to.
    pub agent_count: u64,
}

/// One line of a breakdown of the usage report.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLine {
    /// What the line is about: a day (`YYYY-MM-DD`), a model, a repository path or a brick id.
    pub key: String,
    pub label: String,
    pub totals: UsageTotals,
}

/// What one agent consumed over the period.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageAgent {
    pub id: String,
    pub ticket_ref: String,
    pub title: String,
    pub repo_name: String,
    pub is_archived: bool,
    pub tokens: StepUsage,
    pub active_ms: u64,
    pub wait_ms: u64,
}

/// What the orchestrator consumed over the period.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageOrchestrator {
    pub tokens: StepUsage,
    pub run_count: u64,
    /// Milliseconds its runs lasted: not part of the active time of the agents.
    pub duration_ms: u64,
}

/// What the factory consumed over a period. Only the closed steps of the agents count.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    /// Start of the period, none for all time.
    pub since: Option<String>,
    /// The orchestrator's tokens included.
    pub totals: UsageTotals,
    /// The days that have something to show, oldest first; the orchestrator's tokens included.
    pub days: Vec<UsageLine>,
    /// Most tokens first, as `projects` and `bricks`; the orchestrator's tokens included.
    pub models: Vec<UsageLine>,
    pub projects: Vec<UsageLine>,
    pub bricks: Vec<UsageLine>,
    /// The agents that consumed the most tokens, archived ones included.
    pub top_agents: Vec<UsageAgent>,
    pub orchestrator: UsageOrchestrator,
    /// Closed steps whose tokens could not be read: their time counts, their tokens do not.
    pub steps_without_usage: u64,
}
