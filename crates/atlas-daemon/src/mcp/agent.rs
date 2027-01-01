// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The workflow tools of one agent: their inputs and what each one does.

use serde::Deserialize;
use serde_json::Value;

use crate::contract::{CardContent, CardOption};
use crate::error::{Error, Result};
use crate::service::{AgentService, CompleteStepInput};

use super::{arguments, required};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkOnBranch {
    branch: String,
    base_branch: Option<String>,
}

#[derive(Deserialize)]
struct RequestRepo {
    repo: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProposeNote {
    note: String,
    repo: Option<String>,
    all_projects: Option<bool>,
}

#[derive(Deserialize)]
struct AskUser {
    question: String,
    context: Option<String>,
    #[serde(default)]
    options: Vec<CardOption>,
    advice: Option<String>,
}

#[derive(Deserialize)]
struct RecordDecision {
    subject: String,
    choice: String,
    reason: Option<String>,
}

#[derive(Deserialize)]
struct Reason {
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReplyToThread {
    thread_id: String,
    body: Option<String>,
}

pub(super) async fn call_agent_tool(
    service: &AgentService,
    agent_id: &str,
    tool: &str,
    input: Value,
) -> Result<String> {
    match tool {
        "next_step" => {
            let is_full = input.get("full").and_then(Value::as_bool).unwrap_or(false);
            service.next_step_when_ready(agent_id, is_full).await
        }
        "complete_step" => {
            service
                .complete_step(agent_id, arguments::<CompleteStepInput>(tool, input)?)
                .await
        }
        "work_on_branch" => {
            let input: WorkOnBranch = arguments(tool, input)?;
            required("branch", &input.branch)?;
            service
                .work_on_branch(agent_id, &input.branch, input.base_branch.as_deref())
                .await
        }
        "request_repo" => {
            let input: RequestRepo = arguments(tool, input)?;
            required("repo", &input.repo)?;
            required("reason", &input.reason)?;
            service.request_repo(agent_id, &input.repo, &input.reason).await
        }
        "propose_task" => service.propose_task(agent_id, arguments(tool, input)?),
        "propose_note" => {
            let input: ProposeNote = arguments(tool, input)?;
            service.propose_note(
                agent_id,
                &input.note,
                input.repo.as_deref(),
                input.all_projects.unwrap_or(false),
            )
        }
        "ask_user" => {
            let input: AskUser = arguments(tool, input)?;
            required("question", &input.question)?;
            service.ask_user(
                agent_id,
                CardContent {
                    title: input.question,
                    body: input.context,
                    options: input.options,
                    advice: input.advice,
                    ..CardContent::default()
                },
            )
        }
        "record_decision" => {
            let input: RecordDecision = arguments(tool, input)?;
            service.record_decision(agent_id, &input.subject, &input.choice, input.reason.as_deref())
        }
        "show_report" => service.show_report(agent_id, arguments(tool, input)?),
        "add_capture" => service.add_capture(agent_id, arguments(tool, input)?).await,
        "block" => {
            let input: Reason = arguments(tool, input)?;
            required("reason", &input.reason)?;
            service.block(agent_id, &input.reason)
        }
        "reply_to_thread" => {
            let input: ReplyToThread = arguments(tool, input)?;
            required("threadId", &input.thread_id)?;
            if let Some(body) = &input.body {
                required("body", body)?;
            }
            service
                .reply_to_thread(agent_id, &input.thread_id, input.body.as_deref())
                .await
        }
        _ => Err(Error::refusal(format!("MCP error -32602: Tool {tool} not found"))),
    }
}
