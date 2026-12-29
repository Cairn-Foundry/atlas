// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the usage limits of the Claude subscription.

use serde::Serialize;

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWindow {
    pub used_percent: u32,
    /// Past it, Atlas does nothing by itself.
    pub limit_percent: u32,
    pub resets_at: String,
}

/// A window is absent while nobody told what it holds: outside a subscription, or before the first
/// answer of a session.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaView {
    pub five_hour: Option<QuotaWindow>,
    pub week: Option<QuotaWindow>,
}
