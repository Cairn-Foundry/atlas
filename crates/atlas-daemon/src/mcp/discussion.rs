// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tools of the discussion of a merge request: they read, and hand a request to its channel.

use serde::Deserialize;
use serde_json::Value;

use super::orchestrator::describe_thread;
use super::{Hands, arguments, required};
use crate::error::{Error, Result};
use crate::store::ChannelRecord;

#[derive(Deserialize)]
struct ReadChange {
    path: String,
}

#[derive(Deserialize)]
struct RelayRequest {
    text: String,
}

pub(super) async fn call_discussion_tool(
    hands: &Hands,
    discussion: &ChannelRecord,
    tool: &str,
    input: Value,
) -> Result<String> {
    let service = &hands.service;
    match tool {
        "read_merge_request" => service.describe_discussed(discussion).await,
        "read_change" => {
            let input: ReadChange = arguments(tool, input)?;
            service.describe_change(discussion, &input.path).await
        }
        "read_channel" => {
            let channel_id = service.channel_discussed(discussion)?;
            Ok(describe_thread(&service.thread(Some(&channel_id), None, None)?))
        }
        "relay_request" => {
            let input: RelayRequest = arguments(tool, input)?;
            required("text", input.text.trim())?;
            hands.orchestrator.relay(discussion, input.text.trim())
        }
        _ => Err(Error::refusal(format!("Unknown tool: {tool}"))),
    }
}
