// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The contract of the daemon, shared with its clients, and what only the daemon keeps beside it.

use indexmap::IndexMap;

pub use atlas_contract::*;
pub use atlas_link::DAEMON_NAME;

pub const DAEMON_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Lines of history the daemon keeps for a session's terminal.
pub const TERMINAL_SCROLLBACK_LINES: usize = 5000;

/// Field of `complete_step` that holds a rendering for the user, in Markdown.
pub const REPORT_FIELD: &str = "report";

/// The fields a finished step handed over: its section of the agent's file, in the order the brick asks for them.
pub type StepOutput = IndexMap<String, String>;
