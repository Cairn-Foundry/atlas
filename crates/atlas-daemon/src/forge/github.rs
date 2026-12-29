// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pull requests of GitHub, through `gh`.

use serde_json::{Value, json};

use super::{
    Api, Changes, FailedJob, ForgeReading, ForgeThread, MergeRequestRef, PAGE_SIZE, ThreadNote, excerpt, is_before,
    text_at,
};
use crate::clock::parse_iso;
use crate::contract::{FileChange, MergeRequestState, PipelineState};
use crate::language::tr;
use crate::risk::is_test;

const READ: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      title state isDraft headRefOid headRefName headRepository { nameWithOwner }
      commits(last: 1) { nodes { commit { statusCheckRollup { contexts(first: 100) { nodes {
        __typename
        ... on CheckRun { name status conclusion detailsUrl }
        ... on StatusContext { context state targetUrl }
      } } } } } }
      reviewThreads(first: 100) { nodes {
        id isResolved path line
        first: comments(first: 1) { nodes { body url author { login } } }
        last: comments(last: 100) { nodes { id createdAt viewerDidAuthor author { __typename } } }
      } }
    }
  }
}";

const REPLY: &str = "mutation($thread: ID!, $body: String!) {
  addPullRequestReviewThreadReply(input: { pullRequestReviewThreadId: $thread, body: $body }) { comment { id } }
}";

const READY: &str = "mutation($id: ID!) {
  markPullRequestReadyForReview(input: { pullRequestId: $id }) { pullRequest { id } }
}";

/// A GraphQL request, its body on stdin so no free text goes through a command line.
async fn graphql(api: &Api<'_>, query: &str, variables: Value) -> Result<Value, String> {
    let request = json!({ "query": query, "variables": variables });
    let answer = api.run(&["graphql", "--input", "-"], Some(&request)).await?;
    if let Some(message) = text_at(&answer, "/errors/0/message") {
        return Err(tr!("gh a échoué : {message}", "gh failed: {message}"));
    }
    Ok(answer)
}

fn repository_path(pull: &MergeRequestRef) -> String {
    format!("repos/{}", pull.project)
}

fn pull_path(pull: &MergeRequestRef) -> String {
    format!("{}/pulls/{}", repository_path(pull), pull.number)
}

pub async fn read(api: &Api<'_>, pull: &MergeRequestRef) -> Result<ForgeReading, String> {
    let (owner, name) = pull.project.split_once('/').unwrap_or_default();
    let variables = json!({ "owner": owner, "name": name, "number": pull.number });
    let answer = graphql(api, READ, variables).await?;
    let activity = read_activity(api, pull, &answer).await?;
    parse(&answer, &activity).ok_or_else(|| api.unexpected_answer())
}

pub async fn reply(api: &Api<'_>, thread_id: &str, body: &str) -> Result<String, String> {
    let answer = graphql(api, REPLY, json!({ "thread": thread_id, "body": body })).await?;
    text_at(&answer, "/data/addPullRequestReviewThreadReply/comment/id").ok_or_else(|| api.unexpected_answer())
}

pub async fn changes(api: &Api<'_>, pull: &MergeRequestRef) -> Result<Changes, String> {
    let answer = api
        .get(&format!("{}/files?per_page={PAGE_SIZE}", pull_path(pull)))
        .await?;
    parse_changes(&answer).ok_or_else(|| api.unexpected_answer())
}

pub async fn merge(api: &Api<'_>, pull: &MergeRequestRef, head_sha: &str, is_draft: bool) -> Result<(), String> {
    let pull_path = pull_path(pull);
    if is_draft {
        let details = api.get(&pull_path).await?;
        let id = text_at(&details, "/node_id").ok_or_else(|| api.unexpected_answer())?;
        graphql(api, READY, json!({ "id": id })).await?;
    }
    let method = merge_method(&api.get(&repository_path(pull)).await?);
    let request = json!({ "sha": head_sha, "merge_method": method });
    let path = format!("{pull_path}/merge");
    api.run(&["-X", "PUT", &path, "--input", "-"], Some(&request)).await?;
    Ok(())
}

/// How a repository lets its pull requests be merged, the first it allows of the ones that keep the
/// most of the history.
pub(super) fn merge_method(repository: &Value) -> &'static str {
    [
        ("allow_merge_commit", "merge"),
        ("allow_squash_merge", "squash"),
        ("allow_rebase_merge", "rebase"),
    ]
    .into_iter()
    .find_map(|(key, method)| (repository[key] == true).then_some(method))
    .unwrap_or("merge")
}

/// The latest updates of the source branch, which only the REST API dates.
async fn read_activity(api: &Api<'_>, pull: &MergeRequestRef, answer: &Value) -> Result<Value, String> {
    let details = "/data/repository/pullRequest";
    let repository = text_at(answer, &format!("{details}/headRepository/nameWithOwner"));
    let branch = text_at(answer, &format!("{details}/headRefName"));
    let Some((repository, branch)) = repository.zip(branch) else {
        return Ok(Value::Null);
    };
    let path = format!("repos/{repository}/activity");
    let branch = format!("ref=refs/heads/{branch}");
    let per_page = format!("per_page={PAGE_SIZE}");
    let args = ["-X", "GET", &path, "-f", &branch, "-f", &per_page];
    activity_or_undated(pull, api.run(&args, None).await)
}

/// An activity GitHub does not find (deleted fork, older GitHub Enterprise) leaves the push undated and
/// the rest still followed. Any other failure fails the reading: undated, an answered thread would wake
/// the agent again.
pub(super) fn activity_or_undated(pull: &MergeRequestRef, activity: Result<Value, String>) -> Result<Value, String> {
    match activity {
        Err(error) if error.contains("(HTTP 404)") => {
            let MergeRequestRef { project, number, .. } = pull;
            tracing::warn!("{project}#{number}: {error}");
            Ok(Value::Null)
        }
        activity => activity,
    }
}

pub(super) fn parse_changes(answer: &Value) -> Option<Changes> {
    let files = answer.as_array()?.iter().map(|file| {
        let path = file["filename"].as_str()?.to_owned();
        let count = |key: &str| u32::try_from(file[key].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
        Some(FileChange {
            is_test: is_test(&path),
            path,
            previous_path: text_at(file, "/previous_filename"),
            added: count("additions"),
            removed: count("deletions"),
            patch: text_at(file, "/patch"),
        })
    });
    Some(Changes::new(files.collect::<Option<_>>()?))
}

/// How a check ended, or that it still runs.
enum Outcome {
    Running,
    Succeeded,
    Failed,
    Canceled,
}

fn outcome_of(check: &Value) -> Outcome {
    if check["__typename"] == "StatusContext" {
        return match check["state"].as_str().unwrap_or_default() {
            "PENDING" | "EXPECTED" => Outcome::Running,
            "FAILURE" | "ERROR" => Outcome::Failed,
            _ => Outcome::Succeeded,
        };
    }
    if check["status"].as_str() != Some("COMPLETED") {
        return Outcome::Running;
    }
    match check["conclusion"].as_str().unwrap_or_default() {
        "FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED" => Outcome::Failed,
        "CANCELLED" => Outcome::Canceled,
        _ => Outcome::Succeeded,
    }
}

fn failed_job(check: &Value) -> FailedJob {
    let (name, url) = if check["__typename"] == "StatusContext" {
        (&check["context"], &check["targetUrl"])
    } else {
        (&check["name"], &check["detailsUrl"])
    };
    FailedJob {
        name: name.as_str().unwrap_or_default().to_owned(),
        url: url.as_str().map(str::to_owned),
    }
}

/// The state of the checks of a commit, and the ones that failed.
fn read_checks(checks: &[Value]) -> (PipelineState, Vec<FailedJob>) {
    if checks.is_empty() {
        return (PipelineState::None, Vec::new());
    }
    let mut is_canceled = false;
    let mut failed_jobs = Vec::new();
    for check in checks {
        match outcome_of(check) {
            // A job that failed while others still run is reported with the rest, once all are done.
            Outcome::Running => return (PipelineState::Running, Vec::new()),
            Outcome::Canceled => is_canceled = true,
            Outcome::Failed => failed_jobs.push(failed_job(check)),
            Outcome::Succeeded => {}
        }
    }
    let pipeline = if !failed_jobs.is_empty() {
        PipelineState::Failed
    } else if is_canceled {
        PipelineState::Canceled
    } else {
        PipelineState::Success
    };
    (pipeline, failed_jobs)
}

pub(super) fn parse(answer: &Value, activity: &Value) -> Option<ForgeReading> {
    let pull = answer.pointer("/data/repository/pullRequest")?;
    let state = match (pull["state"].as_str()?, pull["isDraft"].as_bool().unwrap_or(false)) {
        ("MERGED", _) => MergeRequestState::Merged,
        ("CLOSED", _) => MergeRequestState::Closed,
        (_, true) => MergeRequestState::Draft,
        _ => MergeRequestState::Open,
    };
    let checks = pull
        .pointer("/commits/nodes/0/commit/statusCheckRollup/contexts/nodes")
        .and_then(Value::as_array);
    let (pipeline, failed_jobs) = read_checks(checks.map_or(&[], Vec::as_slice));
    // The date of the head commit would not do: an agent commits, answers, and only pushes later.
    let pushed_at = activity
        .as_array()
        .into_iter()
        .flatten()
        .filter(|update| update["after"] == pull["headRefOid"])
        .filter_map(|update| parse_iso(update["timestamp"].as_str()?))
        .max();
    let threads = pull
        .pointer("/reviewThreads/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|thread| thread["isResolved"].as_bool() == Some(false))
        .filter_map(|thread| {
            let first = thread.pointer("/first/nodes/0")?;
            let comments = thread.pointer("/last/nodes")?.as_array()?;
            let last = comments.last()?;
            let notes = comments
                .iter()
                .filter_map(|comment| {
                    Some(ThreadNote {
                        id: comment["id"].as_str()?.to_owned(),
                        is_viewer: comment["viewerDidAuthor"].as_bool() == Some(true),
                        is_bot: comment.pointer("/author/__typename").and_then(Value::as_str) == Some("Bot"),
                        is_before_push: is_before(comment["createdAt"].as_str(), pushed_at),
                    })
                })
                .collect();
            Some(ForgeThread {
                id: thread["id"].as_str()?.to_owned(),
                url: first["url"].as_str().unwrap_or_default().to_owned(),
                author: text_at(first, "/author/login").unwrap_or_default(),
                excerpt: excerpt(first["body"].as_str().unwrap_or_default()),
                path: thread["path"].as_str().map(str::to_owned),
                line: thread["line"].as_u64(),
                last_note_id: text_at(last, "/id")?,
                last_note_at: text_at(last, "/createdAt").unwrap_or_default(),
                notes,
            })
        })
        .collect();
    Some(ForgeReading {
        title: pull["title"].as_str()?.to_owned(),
        state,
        head_sha: pull["headRefOid"].as_str().unwrap_or_default().to_owned(),
        pipeline,
        failed_jobs,
        threads,
    })
}
