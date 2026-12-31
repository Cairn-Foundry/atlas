// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What ties a session of Claude Code to the daemon: the variables it is given, the headers its
//! hooks send back and the routes it calls.

pub const URL_VARIABLE: &str = "ATLAS_URL";
pub const TOKEN_VARIABLE: &str = "ATLAS_TOKEN";
pub const AGENT_VARIABLE: &str = "ATLAS_AGENT_ID";
pub const SESSION_VARIABLE: &str = "ATLAS_SESSION_ID";
pub const THREAD_VARIABLE: &str = "ATLAS_THREAD";

pub const AGENT_HEADER: &str = "X-Atlas-Agent";
pub const SESSION_HEADER: &str = "X-Atlas-Session";
/// The thread of the orchestrator that calls: `main`, or the id of a channel.
pub const THREAD_HEADER: &str = "X-Atlas-Thread";

pub const HOOKS: &str = "/hooks/";
/// Where the hook of `PERMISSION_HOOK` waits for the master.
pub const PERMISSION_ROUTE: &str = "/hooks/pre-tool-use";
/// What the script of a habit asks Atlas, under the id of its run.
pub const SCRIPTS: &str = "/scripts/";
pub const AGENT_MCP: &str = "/mcp/agent/";
pub const ORCHESTRATOR_MCP: &str = "/mcp/orchestrator";
pub const MAIN_THREAD_MCP: &str = "/mcp/orchestrator/queue";
pub const CHANNEL_MCP: &str = "/mcp/orchestrator/channel/";
