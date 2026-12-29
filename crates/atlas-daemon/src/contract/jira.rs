// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The connection to Jira, as the settings show it and as the master gives it.

use serde::{Deserialize, Serialize};

/// Never holds the token: it does not leave the daemon.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JiraView {
    pub site: String,
    /// Name of the account the token belongs to.
    pub account: String,
    /// Why the last reading failed, none when it went through.
    pub problem: Option<String>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Deserialize)]
pub struct JiraInput {
    pub site: String,
    /// The address of the account on Jira Cloud. Empty for a personal access token of a Jira Data
    /// Center.
    #[serde(default)]
    pub email: String,
    pub token: String,
}
