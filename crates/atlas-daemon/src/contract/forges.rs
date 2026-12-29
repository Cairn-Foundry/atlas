// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The forges connected with a token, as the settings show them and as the master gives them.

use serde::{Deserialize, Serialize};

use super::Forge;

/// Never holds the token: it does not leave the daemon.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeAccountView {
    pub forge: Forge,
    /// Tells it from the others: there is one account for each host.
    pub host: String,
    /// Name of the account the token belongs to.
    pub account: String,
    /// Why the forge turns it down, none when it does not.
    pub problem: Option<String>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Deserialize)]
pub struct ForgeAccountInput {
    /// Any page of the forge: which one it is, it says itself.
    pub address: String,
    pub token: String,
}
