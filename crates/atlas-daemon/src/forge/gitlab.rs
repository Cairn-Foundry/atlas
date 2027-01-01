// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The merge requests of GitLab.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{
    Api, Changes, FailedJob, ForgeReading, ForgeThread, MergeRequestRef, PAGE_SIZE, Reviews, ThreadNote, excerpt,
    is_before, reviews, text_at,
};
use crate::clock::parse_iso;
use crate::contract::{FileChange, FileStatus, MergeOptions, MergeRequestState, PipelineState};
use crate::language::tr;
use crate::risk::is_test;

/// A project as the API names it: its path, encoded.
pub(super) fn project_path(project: &str) -> String {
    format!("projects/{}", project.replace('/', "%2F"))
}

pub(super) fn merge_request_path(merge_request: &MergeRequestRef) -> String {
    let project = project_path(&merge_request.project);
    format!("{project}/merge_requests/{}", merge_request.number)
}

pub async fn read(api: &Api, merge_request: &MergeRequestRef) -> Result<ForgeReading, String> {
    let base = merge_request_path(merge_request);
    let details = api.get(&base).await?;
    let discussions = api.get(&format!("{base}/discussions?per_page={PAGE_SIZE}")).await?;
    let pipeline_id = details.pointer("/head_pipeline/id").and_then(Value::as_u64);
    let is_failed = details.pointer("/head_pipeline/status").and_then(Value::as_str) == Some("failed");
    let jobs = match pipeline_id.filter(|_| is_failed) {
        Some(id) => {
            let project = project_path(&merge_request.project);
            let path = format!("{project}/pipelines/{id}/jobs?scope[]=failed&per_page={PAGE_SIZE}");
            Some(api.get(&path).await?)
        }
        None => None,
    };
    let viewer = text_at(&api.get("user").await?, "/username");
    let versions = api.get(&format!("{base}/versions?per_page={PAGE_SIZE}")).await?;
    let approvals = api.get(&format!("{base}/approvals")).await?;
    let reviews = reviews::of_gitlab(&discussions, &approvals, viewer.as_deref(), last_push(&versions));
    let reading = parse(&details, &discussions, jobs.as_ref(), viewer.as_deref(), &versions);
    reading
        .map(|reading| ForgeReading { reviews, ..reading })
        .ok_or_else(|| api.unexpected_answer())
}

/// A version is made by each push to the source branch.
fn last_push(versions: &Value) -> Option<DateTime<Utc>> {
    let versions = versions.as_array().into_iter().flatten();
    versions
        .filter_map(|version| parse_iso(version["created_at"].as_str()?))
        .max()
}

pub async fn reply(api: &Api, merge_request: &MergeRequestRef, thread_id: &str, body: &str) -> Result<String, String> {
    let path = format!("{}/discussions/{thread_id}/notes", merge_request_path(merge_request));
    let answer = api.call("POST", &path, Some(json!({ "body": body }))).await?;
    id_at(&answer, "/id").ok_or_else(|| api.unexpected_answer())
}

pub async fn changes(api: &Api, merge_request: &MergeRequestRef) -> Result<Changes, String> {
    let path = format!("{}/diffs?per_page={PAGE_SIZE}", merge_request_path(merge_request));
    parse_changes(&api.get(&path).await?).ok_or_else(|| api.unexpected_answer())
}

pub async fn merge(
    api: &Api,
    merge_request: &MergeRequestRef,
    head_sha: &str,
    is_draft: bool,
    options: MergeOptions,
) -> Result<(), String> {
    let path = merge_request_path(merge_request);
    if is_draft {
        let details = api.get(&path).await?;
        let title = text_at(&details, "/title").ok_or_else(|| api.unexpected_answer())?;
        api.call("PUT", &path, Some(json!({ "title": without_draft_prefix(&title) })))
            .await?;
    }
    let request = json!({
        "sha": head_sha,
        "squash": options.squashes,
        "should_remove_source_branch": options.deletes_branch,
    });
    api.call("PUT", &format!("{path}/merge"), Some(request)).await?;
    Ok(())
}

/// Approves the merge request at `head_sha`, or takes the approval of the account back.
pub async fn approve(
    api: &Api,
    merge_request: &MergeRequestRef,
    head_sha: &str,
    is_approved: bool,
) -> Result<(), String> {
    let path = merge_request_path(merge_request);
    // GitLab answers 401, as to a bad token, to an account that approved already or may not.
    let approvals = api.get(&format!("{path}/approvals")).await?;
    if approvals["user_has_approved"] == is_approved {
        return Ok(());
    }
    if is_approved && approvals["user_can_approve"] == false {
        return Err(tr!(
            "votre compte GitLab ne peut pas approuver cette MR",
            "your GitLab account may not approve this MR"
        ));
    }
    let (action, request) = if is_approved {
        ("approve", json!({ "sha": head_sha }))
    } else {
        ("unapprove", json!({}))
    };
    api.call("POST", &format!("{path}/{action}"), Some(request)).await?;
    Ok(())
}

/// The title of a draft without what makes it one.
pub(super) fn without_draft_prefix(title: &str) -> &str {
    let mut title = title.trim();
    for prefix in ["Draft:", "[Draft]", "(Draft)"] {
        let start = title.get(..prefix.len());
        if start.is_some_and(|start| start.eq_ignore_ascii_case(prefix)) {
            title = title[prefix.len()..].trim_start();
        }
    }
    title
}

/// The lines a patch adds and removes.
fn count_lines(patch: &str) -> (u32, u32) {
    let count = |sign: char| {
        let lines = patch.lines().filter(|line| line.starts_with(sign)).count();
        u32::try_from(lines).unwrap_or(u32::MAX)
    };
    (count('+'), count('-'))
}

pub(super) fn parse_changes(answer: &Value) -> Option<Changes> {
    let files = answer.as_array()?.iter().map(|file| {
        let path = file["new_path"].as_str()?.to_owned();
        // A diff GitLab holds back comes empty.
        let patch = text_at(file, "/diff").filter(|diff| !diff.is_empty());
        let (added, removed) = patch.as_deref().map_or((0, 0), count_lines);
        Some(FileChange {
            is_test: is_test(&path),
            previous_path: text_at(file, "/old_path").filter(|previous| *previous != path),
            status: if file["new_file"] == true {
                FileStatus::Added
            } else if file["deleted_file"] == true {
                FileStatus::Removed
            } else {
                FileStatus::Changed
            },
            path,
            added,
            removed,
            patch,
        })
    });
    Some(Changes::new(files.collect::<Option<_>>()?))
}

/// An id, a number for most objects and a text for some, read as text.
pub(super) fn id_at(value: &Value, pointer: &str) -> Option<String> {
    match value.pointer(pointer)? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// The API does not flag bots: the token and service accounts are told by their names.
pub(super) fn is_bot_username(username: &str) -> bool {
    let is_token = (username.starts_with("project_") || username.starts_with("group_")) && username.contains("_bot");
    is_token
        || ["[bot]", "-bot", "_bot"]
            .iter()
            .any(|suffix| username.ends_with(suffix))
        || username.starts_with("coderabbit")
}

pub(super) fn parse(
    details: &Value,
    discussions: &Value,
    jobs: Option<&Value>,
    viewer: Option<&str>,
    versions: &Value,
) -> Option<ForgeReading> {
    let state = match (details["state"].as_str()?, details["draft"].as_bool().unwrap_or(false)) {
        ("merged", _) => MergeRequestState::Merged,
        ("closed" | "locked", _) => MergeRequestState::Closed,
        (_, true) => MergeRequestState::Draft,
        _ => MergeRequestState::Open,
    };
    let head_sha = details["sha"].as_str().unwrap_or_default().to_owned();
    let head_pipeline = details.get("head_pipeline").filter(|pipeline| !pipeline.is_null());
    // A pipeline of an earlier commit says nothing of the last one, which may get none.
    let pipeline = match head_pipeline.filter(|pipeline| pipeline["sha"].as_str() == Some(head_sha.as_str())) {
        None => PipelineState::None,
        Some(pipeline) => match pipeline["status"].as_str().unwrap_or_default() {
            "success" | "manual" | "skipped" => PipelineState::Success,
            "failed" => PipelineState::Failed,
            "canceled" | "canceling" => PipelineState::Canceled,
            _ => PipelineState::Running,
        },
    };
    let failed_jobs = match (pipeline, jobs.and_then(Value::as_array)) {
        (PipelineState::Failed, Some(jobs)) => jobs
            .iter()
            .filter(|job| job["allow_failure"].as_bool() != Some(true))
            .map(|job| FailedJob {
                name: job["name"].as_str().unwrap_or_default().to_owned(),
                url: job["web_url"].as_str().map(str::to_owned),
            })
            .collect(),
        _ => Vec::new(),
    };
    let url = details["web_url"].as_str().unwrap_or_default();
    let pushed_at = last_push(versions);
    let threads = discussions
        .as_array()?
        .iter()
        .filter_map(|discussion| {
            let notes = discussion["notes"].as_array()?;
            let resolvable: Vec<&Value> = notes
                .iter()
                .filter(|note| note["resolvable"].as_bool() == Some(true))
                .collect();
            if resolvable.is_empty() || resolvable.iter().all(|note| note["resolved"].as_bool() == Some(true)) {
                return None;
            }
            let (first, last) = (notes.first()?, notes.last()?);
            // A system note, such as "changed this line", says nothing anyone waits on.
            let thread_notes = notes
                .iter()
                .filter(|note| note["system"].as_bool() != Some(true))
                .filter_map(|note| {
                    let username = note.pointer("/author/username").and_then(Value::as_str);
                    Some(ThreadNote {
                        id: id_at(note, "/id")?,
                        is_viewer: username.is_some() && username == viewer,
                        is_bot: username.is_some_and(is_bot_username),
                        is_before_push: is_before(note["created_at"].as_str(), pushed_at),
                    })
                })
                .collect();
            Some(ForgeThread {
                id: discussion["id"].as_str()?.to_owned(),
                url: format!("{url}#note_{}", id_at(first, "/id")?),
                author: text_at(first, "/author/username").unwrap_or_default(),
                excerpt: excerpt(first["body"].as_str().unwrap_or_default()),
                path: text_at(first, "/position/new_path"),
                line: first.pointer("/position/new_line").and_then(Value::as_u64),
                last_note_id: id_at(last, "/id")?,
                last_note_at: text_at(last, "/created_at").unwrap_or_default(),
                notes: thread_notes,
            })
        })
        .collect();
    // Until GitLab has checked, it says there is no conflict.
    let is_checking = matches!(
        details["merge_status"].as_str(),
        Some("unchecked" | "checking" | "cannot_be_merged_recheck")
    );
    Some(ForgeReading {
        title: details["title"].as_str()?.to_owned(),
        state,
        head_sha,
        pipeline,
        failed_jobs,
        threads,
        target_branch: details["target_branch"].as_str().unwrap_or_default().to_owned(),
        has_conflicts: details["has_conflicts"].as_bool().filter(|_| !is_checking),
        is_merged_by_viewer: viewer.is_some()
            && ["/merge_user/username", "/merged_by/username"]
                .into_iter()
                .any(|path| details.pointer(path).and_then(Value::as_str) == viewer),
        reviews: Reviews::default(),
    })
}
