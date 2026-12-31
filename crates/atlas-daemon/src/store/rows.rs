// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading the rows of the registry into records, and records into the views the clients receive.

use crate::language::tr;
use std::path::Path;

use rusqlite::Row;

use crate::catalogue::Catalogue;
use crate::contract::{
    AgentReport, AgentStatus, AgentStepView, AgentView, ArchivedWorkflowView, ChannelRef, ChatMessage,
    MergeRequestState, MergeRequestView, MessageAction, MessageKind, MessageRole, PendingPlanView, PipelineState,
    REPORT_FIELD, RepoView, SessionView, StepField, StepState, StepUsage,
};
use crate::forge::parse_merge_request_url;
use crate::usage::workflow_summary;

use crate::brick::Effort;

use super::{AgentRecord, ExtraWorkspace, MergeRequestRecord, StepRecord, UsageRun, UsageStep};

pub(super) fn invalid(column: &str, value: &str) -> rusqlite::Error {
    rusqlite::Error::InvalidColumnName(tr!(
        "{column} : valeur inconnue ({value})",
        "{column}: unknown value ({value})"
    ))
}

pub(super) fn json_column<T: serde::de::DeserializeOwned>(column: &str, source: &str) -> rusqlite::Result<T> {
    serde_json::from_str(source).map_err(|_| invalid(column, source))
}

pub(super) fn to_step(row: &Row<'_>) -> rusqlite::Result<StepRecord> {
    let state: String = row.get("state")?;
    let input_tokens: Option<u64> = row.get("input_tokens")?;
    let usage = match input_tokens {
        None => None,
        Some(input_tokens) => Some(StepUsage {
            input_tokens,
            output_tokens: row.get::<_, Option<u64>>("output_tokens")?.unwrap_or(0),
            cache_read_tokens: row.get::<_, Option<u64>>("cache_read_tokens")?.unwrap_or(0),
            cache_write_tokens: row.get::<_, Option<u64>>("cache_write_tokens")?.unwrap_or(0),
        }),
    };
    let output: Option<String> = row.get("output")?;
    let effort: Option<String> = row.get("effort")?;
    Ok(StepRecord {
        id: row.get("id")?,
        brick_id: row.get("brick_id")?,
        name: row.get("name")?,
        state: StepState::parse(&state).ok_or_else(|| invalid("state", &state))?,
        pass: row.get("pass")?,
        model: row.get("model")?,
        effort: effort
            .map(|effort| Effort::parse(&effort).ok_or_else(|| invalid("effort", &effort)))
            .transpose()?,
        started_at: row.get("started_at")?,
        ended_at: row.get("ended_at")?,
        wait_ms: row.get("wait_ms")?,
        usage,
        tool_calls: row.get("tool_calls")?,
        output: output.map(|source| json_column("output", &source)).transpose()?,
        session_id: row.get("session_id")?,
        head_sha: row.get("head_sha")?,
        findings: row.get("findings")?,
        submitted_at: row.get("submitted_at")?,
        submissions: row.get("submissions")?,
    })
}

fn folder_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

pub(super) fn to_agent(
    row: &Row<'_>,
    steps: Vec<StepRecord>,
    workspaces: Vec<ExtraWorkspace>,
    merge_requests: Vec<MergeRequestRecord>,
) -> rusqlite::Result<AgentRecord> {
    let repo_path: String = row.get("repo_path")?;
    let status: String = row.get("status")?;
    Ok(AgentRecord {
        id: row.get("id")?,
        ticket_ref: row.get("ticket_ref")?,
        title: row.get("title")?,
        repo_name: row
            .get::<_, Option<String>>("repo_name")?
            .unwrap_or_else(|| folder_name(&repo_path)),
        repo_path,
        worktree_path: row.get("worktree_path")?,
        branch: row.get("branch")?,
        base_branch: row.get("base_branch")?,
        step_id: row.get("step_id")?,
        steps,
        workspaces,
        status: AgentStatus::parse(&status).ok_or_else(|| invalid("status", &status))?,
        status_reason: row.get("status_reason")?,
        step_started_at: row.get("step_started_at")?,
        step_wait_ms: row.get("step_wait_ms")?,
        waiting_since: row.get("waiting_since")?,
        merge_requests,
        live_session_id: row.get("live_session_id")?,
        threshold_alerted: row.get("threshold_alerted")?,
        note: row.get("note")?,
        stop_blocks: row.get("stop_blocks")?,
        owns_worktree: row.get("owns_worktree")?,
        archived_at: row.get("archived_at")?,
        channel: match row.get::<_, Option<String>>("channel_id")? {
            None => None,
            Some(id) => Some(ChannelRef {
                id,
                title: row.get("channel_title")?,
                ticket_ref: row.get("channel_ticket_ref")?,
            }),
        },
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

pub(super) fn to_usage_step(row: &Row<'_>) -> rusqlite::Result<UsageStep> {
    let step = to_step(row)?;
    let repo_path: String = row.get("repo_path")?;
    Ok(UsageStep {
        agent_id: row.get("agent_id")?,
        ticket_ref: row.get("ticket_ref")?,
        title: row.get("title")?,
        repo_name: row
            .get::<_, Option<String>>("repo_name")?
            .unwrap_or_else(|| folder_name(&repo_path)),
        repo_path,
        is_archived: row.get::<_, Option<String>>("archived_at")?.is_some(),
        brick_id: step.brick_id,
        name: step.name,
        model: step.model,
        started_at: step.started_at,
        ended_at: row.get("ended_at")?,
        wait_ms: step.wait_ms,
        usage: step.usage,
    })
}

pub(super) fn to_usage_run(row: &Row<'_>) -> rusqlite::Result<UsageRun> {
    Ok(UsageRun {
        model: row.get("model")?,
        usage: StepUsage {
            input_tokens: row.get("input_tokens")?,
            output_tokens: row.get("output_tokens")?,
            cache_read_tokens: row.get("cache_read_tokens")?,
            cache_write_tokens: row.get("cache_write_tokens")?,
        },
        duration_ms: row.get("duration_ms")?,
        created_at: row.get("created_at")?,
    })
}

pub(super) fn to_session(row: &Row<'_>) -> rusqlite::Result<SessionView> {
    Ok(SessionView {
        id: row.get("id")?,
        agent_id: row.get("agent_id")?,
        group: row.get("group_id")?,
        model: row.get("model")?,
        step_id: row.get("step_id")?,
        started_at: row.get("started_at")?,
        ended_at: row.get("ended_at")?,
        outcome: row.get("outcome")?,
    })
}

pub(super) fn to_message(row: &Row<'_>) -> rusqlite::Result<ChatMessage> {
    let role: String = row.get("role")?;
    let kind: String = row.get("kind")?;
    let card: Option<String> = row.get("card")?;
    let actions: Option<String> = row.get("actions")?;
    let agent_id: Option<String> = row.get("agent_id")?;
    let actions = match actions {
        Some(source) => json_column("actions", &source)?,
        // Messages stored before actions existed offered the session of their agent.
        None if agent_id.is_some() => vec![MessageAction::Session],
        None => Vec::new(),
    };
    Ok(ChatMessage {
        id: row.get("id")?,
        role: if role == "user" {
            MessageRole::User
        } else {
            MessageRole::Assistant
        },
        sender: row
            .get::<_, Option<String>>("sender")?
            .map(|source| json_column("sender", &source))
            .transpose()?,
        kind: MessageKind::parse(&kind).ok_or_else(|| invalid("kind", &kind))?,
        topic: row
            .get::<_, Option<String>>("topic")?
            .map(|source| json_column("topic", &source))
            .transpose()?,
        text: row.get("text")?,
        card: card.map(|source| json_column("card", &source)).transpose()?,
        actions,
        agent_id,
        channel_id: row.get("channel_id")?,
        card_id: row.get("card_id")?,
        suggestions: row
            .get::<_, Option<String>>("suggestions")?
            .map(|source| json_column("suggestions", &source))
            .transpose()?
            .unwrap_or_default(),
        created_at: row.get("created_at")?,
    })
}

pub(super) fn to_repo(row: &Row<'_>) -> rusqlite::Result<RepoView> {
    let prefixes: String = row.get("ticket_prefixes")?;
    let notes: String = row.get("notes")?;
    Ok(RepoView {
        name: row.get("name")?,
        path: row.get("path")?,
        ticket_prefixes: json_column::<Vec<String>>("ticket_prefixes", &prefixes)?
            .iter()
            .map(|prefix| prefix.to_uppercase())
            .collect(),
        base_branch: row.get("base_branch")?,
        notes: json_column("notes", &notes)?,
        setup: row.get("setup")?,
        preview: row.get("preview")?,
    })
}

/// The fields a step handed over, the report left out: it is shown apart.
fn delivered_fields(step: &StepRecord) -> Vec<StepField> {
    step.output
        .iter()
        .flatten()
        .filter(|(name, _)| name.as_str() != REPORT_FIELD)
        .map(|(name, text)| StepField {
            name: name.clone(),
            text: text.clone(),
        })
        .collect()
}

/// The plan of the current step while it waits for the user; an agent off the board waits for nothing.
fn pending_plan(agent: &AgentRecord) -> Option<PendingPlanView> {
    let step = agent.current_step().filter(|_| agent.archived_at.is_none())?;
    Some(PendingPlanView {
        step_id: step.id.clone(),
        step_name: step.name.clone(),
        version: step.submissions,
        submitted_at: step.submitted_at.clone()?,
        fields: delivered_fields(step),
    })
}

fn to_step_view(step: &StepRecord) -> AgentStepView {
    AgentStepView {
        id: step.id.clone(),
        brick_id: step.brick_id.clone(),
        name: step.name.clone(),
        state: step.state,
        pass: step.pass,
        model: step.model.clone(),
        effort: step.effort,
        started_at: step.started_at.clone(),
        ended_at: step.ended_at.clone(),
        wait_ms: step.wait_ms,
        usage: step.usage,
        tool_calls: step.tool_calls,
        findings: step.findings,
        delivered: delivered_fields(step),
    }
}

/// The report of the last finished step that wrote one: a later one replaces it.
fn latest_report(steps: &[StepRecord]) -> Option<AgentReport> {
    steps.iter().rev().find_map(|step| {
        let written_at = step.ended_at.clone()?;
        let markdown = step.output.as_ref()?.get(REPORT_FIELD)?.clone();
        Some(AgentReport {
            step_name: step.name.clone(),
            markdown,
            written_at,
        })
    })
}

pub(super) fn to_merge_request(row: &Row<'_>) -> rusqlite::Result<MergeRequestRecord> {
    let state: Option<String> = row.get("state")?;
    let pipeline: Option<String> = row.get("pipeline")?;
    Ok(MergeRequestRecord {
        url: row.get("url")?,
        title: row.get("title")?,
        state: state
            .map(|state| MergeRequestState::parse(&state).ok_or_else(|| invalid("state", &state)))
            .transpose()?,
        pipeline: pipeline
            .map(|pipeline| PipelineState::parse(&pipeline).ok_or_else(|| invalid("pipeline", &pipeline)))
            .transpose()?,
        head_sha: row.get("head_sha")?,
        threads: json_column("threads", &row.get::<_, String>("threads")?)?,
        failed_jobs: json_column("failed_jobs", &row.get::<_, String>("failed_jobs")?)?,
        answers: json_column("answers", &row.get::<_, String>("answers")?)?,
        checked_at: row.get("checked_at")?,
        read_error: row.get("read_error")?,
        target_branch: row.get("target_branch")?,
        has_conflicts: row.get("has_conflicts")?,
        reviews: json_column("reviews", &row.get::<_, String>("reviews")?)?,
    })
}

fn to_merge_request_view(merge_request: &MergeRequestRecord) -> MergeRequestView {
    let url = &merge_request.url;
    let (forge, project, number) = match parse_merge_request_url(url) {
        Some(found) => (Some(found.forge), found.project, Some(found.number)),
        None => (
            None,
            url.split_once("://")
                .map_or(url.as_str(), |(_, rest)| rest.split('/').next().unwrap_or(rest))
                .to_owned(),
            None,
        ),
    };
    let pending = u32::try_from(merge_request.pending_threads().count()).unwrap_or(u32::MAX);
    let open = u32::try_from(merge_request.threads.len()).unwrap_or(u32::MAX);
    MergeRequestView {
        url: url.clone(),
        forge,
        project,
        number,
        title: merge_request.title.clone(),
        state: merge_request.state,
        pipeline: merge_request.pipeline,
        pending_threads: pending,
        answered_threads: open - pending,
        checked_at: merge_request.checked_at.clone(),
        read_error: merge_request.read_error.clone(),
    }
}

/// The archive line of an agent; `None` when it is on the board.
pub fn to_archived_workflow_view(agent: &AgentRecord) -> Option<ArchivedWorkflowView> {
    Some(ArchivedWorkflowView {
        id: agent.id.clone(),
        ticket_ref: agent.ticket_ref.clone(),
        title: agent.title.clone(),
        repo_name: agent.repo_name.clone(),
        branch: agent.branch.clone(),
        archived_at: agent.archived_at.clone()?,
    })
}

pub fn to_agent_view(agent: &AgentRecord, catalogue: &Catalogue) -> AgentView {
    AgentView {
        id: agent.id.clone(),
        ticket_ref: agent.ticket_ref.clone(),
        title: agent.title.clone(),
        repo_name: agent.repo_name.clone(),
        repo_path: agent.repo_path.clone(),
        worktree_path: agent.worktree_path.clone(),
        branch: agent.branch.clone(),
        extra_repos: agent
            .workspaces
            .iter()
            .map(|workspace| workspace.repo_name.clone())
            .collect(),
        step_id: agent.step_id.clone(),
        steps: agent.steps.iter().map(to_step_view).collect(),
        summary: workflow_summary(&agent.steps, catalogue),
        status: agent.status,
        status_reason: agent.status_reason.clone(),
        step_started_at: agent.step_started_at.clone(),
        waiting_since: agent.waiting_since.clone(),
        merge_requests: agent.merge_requests.iter().map(to_merge_request_view).collect(),
        live_session_id: agent.live_session_id.clone(),
        report: latest_report(&agent.steps),
        channel: agent.channel.clone(),
        pending_plan: pending_plan(agent),
        created_at: agent.created_at.clone(),
        updated_at: agent.updated_at.clone(),
    }
}
