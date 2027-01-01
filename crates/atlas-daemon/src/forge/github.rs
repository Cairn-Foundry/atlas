// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pull requests of GitHub.

use atlas_link::routes::encoded;
use serde_json::{Value, json};

use super::{
    Api, Changes, FailedJob, ForgeReading, ForgeThread, MergeRequestRef, PAGE_SIZE, ThreadNote, excerpt, is_before,
    reviews, text_at,
};
use crate::clock::parse_iso;
use crate::contract::{FileChange, FileStatus, MergeOptions, MergeRequestState, PipelineState};
use crate::language::tr;
use crate::risk::is_test;

const READ: &str = "query($owner: String!, $name: String!, $number: Int!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      title state mergedBy { login } isDraft mergeable baseRefName headRefOid headRefName headRepository { nameWithOwner }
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
      latestOpinionatedReviews(first: 100) { nodes { state viewerDidAuthor author { login } commit { oid } } }
      reviews(last: 50) { nodes { submittedAt viewerDidAuthor author { __typename } } }
      comments(last: 50) { nodes { createdAt viewerDidAuthor author { __typename } } }
    }
  }
}";

const REPLY: &str = "mutation($thread: ID!, $body: String!) {
  addPullRequestReviewThreadReply(input: { pullRequestReviewThreadId: $thread, body: $body }) { comment { id } }
}";

const READY: &str = "mutation($id: ID!) {
  markPullRequestReadyForReview(input: { pullRequestId: $id }) { pullRequest { id } }
}";

pub(super) fn repository_path(pull: &MergeRequestRef) -> String {
    format!("repos/{}", pull.project)
}

pub(super) fn pull_path(pull: &MergeRequestRef) -> String {
    format!("{}/pulls/{}", repository_path(pull), pull.number)
}

pub async fn read(api: &Api, pull: &MergeRequestRef) -> Result<ForgeReading, String> {
    let (owner, name) = pull.project.split_once('/').unwrap_or_default();
    let variables = json!({ "owner": owner, "name": name, "number": pull.number });
    let answer = api.graphql(READ, variables).await?;
    let activity = read_activity(api, pull, &answer).await?;
    parse(&answer, &activity).ok_or_else(|| api.unexpected_answer())
}

pub async fn reply(api: &Api, thread_id: &str, body: &str) -> Result<String, String> {
    let answer = api.graphql(REPLY, json!({ "thread": thread_id, "body": body })).await?;
    text_at(&answer, "/data/addPullRequestReviewThreadReply/comment/id").ok_or_else(|| api.unexpected_answer())
}

pub async fn changes(api: &Api, pull: &MergeRequestRef) -> Result<Changes, String> {
    let answer = api
        .get(&format!("{}/files?per_page={PAGE_SIZE}", pull_path(pull)))
        .await?;
    parse_changes(&answer).ok_or_else(|| api.unexpected_answer())
}

pub async fn merge(
    api: &Api,
    pull: &MergeRequestRef,
    head_sha: &str,
    is_draft: bool,
    options: MergeOptions,
) -> Result<(), String> {
    let pull_path = pull_path(pull);
    let Some(method) = merge_method(&api.get(&repository_path(pull)).await?, options.squashes) else {
        return Err(tr!(
            "ce dépôt ne laisse pas squasher les commits",
            "this repository does not let commits be squashed"
        ));
    };
    let details = api.get(&pull_path).await?;
    if is_draft {
        let id = text_at(&details, "/node_id").ok_or_else(|| api.unexpected_answer())?;
        api.graphql(READY, json!({ "id": id })).await?;
    }
    let request = json!({ "sha": head_sha, "merge_method": method });
    let path = format!("{pull_path}/merge");
    api.call("PUT", &path, Some(request)).await?;
    if options.deletes_branch
        && let Some(path) = branch_to_delete(&details)
        // Merged all the same: GitHub may have deleted the branch by itself.
        && let Err(error) = api.call("DELETE", &path, None).await
    {
        tracing::warn!("{path}: {error}");
    }
    Ok(())
}

/// Where the source branch of a pull request is deleted; none for the branch of a fork, which is
/// not the user's to delete.
pub(super) fn branch_to_delete(details: &Value) -> Option<String> {
    let repository = text_at(details, "/head/repo/full_name")?;
    let is_same = text_at(details, "/base/repo/full_name").as_ref() == Some(&repository);
    let branch = text_at(details, "/head/ref").filter(|_| is_same)?;
    let branch: Vec<String> = branch.split('/').map(|part| encoded(part).to_string()).collect();
    Some(format!("repos/{repository}/git/refs/heads/{}", branch.join("/")))
}

/// Approves the pull request at `head_sha`, or dismisses the approvals of the account.
pub async fn approve(api: &Api, pull: &MergeRequestRef, head_sha: &str, is_approved: bool) -> Result<(), String> {
    let pull_path = pull_path(pull);
    let viewer = text_at(&api.get("user").await?, "/login").ok_or_else(|| api.unexpected_answer())?;
    if is_approved {
        // GitHub says it in an answer where nothing but the status can be read.
        if text_at(&api.get(&pull_path).await?, "/user/login").as_ref() == Some(&viewer) {
            return Err(tr!(
                "GitHub ne laisse pas approuver sa propre PR",
                "GitHub does not let anyone approve their own PR"
            ));
        }
        let review = json!({ "commit_id": head_sha, "event": "APPROVE" });
        api.call("POST", &format!("{pull_path}/reviews"), Some(review)).await?;
        return Ok(());
    }
    let reviews = api.get(&format!("{pull_path}/reviews?per_page={PAGE_SIZE}")).await?;
    // An earlier approval would hold again once the last one is dismissed.
    for review in reviews.as_array().ok_or_else(|| api.unexpected_answer())? {
        if review["state"] != "APPROVED" || review.pointer("/user/login").and_then(Value::as_str) != Some(&viewer) {
            continue;
        }
        let id = review["id"].as_u64().ok_or_else(|| api.unexpected_answer())?;
        let path = format!("{pull_path}/reviews/{id}/dismissals");
        let request = json!({ "message": "Approval taken back.", "event": "DISMISS" });
        api.call("PUT", &path, Some(request)).await?;
    }
    Ok(())
}

/// How a repository lets its pull requests be merged: squashed when asked, none if it does not allow
/// it, else the first it allows of the ones that keep the most of the history.
pub(super) fn merge_method(repository: &Value, squashes: bool) -> Option<&'static str> {
    if squashes {
        return (repository["allow_squash_merge"] != false).then_some("squash");
    }
    let allowed = [
        ("allow_merge_commit", "merge"),
        ("allow_rebase_merge", "rebase"),
        ("allow_squash_merge", "squash"),
    ]
    .into_iter()
    .find_map(|(key, method)| (repository[key] == true).then_some(method));
    Some(allowed.unwrap_or("merge"))
}

/// The latest updates of the source branch, which only the REST API dates.
async fn read_activity(api: &Api, pull: &MergeRequestRef, answer: &Value) -> Result<Value, String> {
    let details = "/data/repository/pullRequest";
    let repository = text_at(answer, &format!("{details}/headRepository/nameWithOwner"));
    let branch = text_at(answer, &format!("{details}/headRefName"));
    let Some((repository, branch)) = repository.zip(branch) else {
        return Ok(Value::Null);
    };
    let branch = format!("refs/heads/{branch}");
    let path = format!(
        "repos/{repository}/activity?ref={}&per_page={PAGE_SIZE}",
        encoded(&branch)
    );
    activity_or_undated(pull, api.get(&path).await)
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
            status: match file["status"].as_str() {
                Some("added") => FileStatus::Added,
                Some("removed") => FileStatus::Removed,
                _ => FileStatus::Changed,
            },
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
    let viewer = text_at(answer, "/data/viewer/login");
    let reviews = reviews::of_github(pull, activity, viewer.as_deref());
    Some(ForgeReading {
        title: pull["title"].as_str()?.to_owned(),
        state,
        head_sha: pull["headRefOid"].as_str().unwrap_or_default().to_owned(),
        pipeline,
        failed_jobs,
        threads,
        target_branch: pull["baseRefName"].as_str().unwrap_or_default().to_owned(),
        has_conflicts: match pull["mergeable"].as_str() {
            Some("CONFLICTING") => Some(true),
            Some("MERGEABLE") => Some(false),
            _ => None,
        },
        is_merged_by_viewer: text_at(pull, "/mergedBy/login").is_some_and(|login| viewer == Some(login)),
        reviews,
    })
}
