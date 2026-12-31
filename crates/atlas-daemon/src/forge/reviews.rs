// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What people say of a merge request: who approves it, when a colleague last did something on it,
//! and the threads still open, read whole for the user and resolved for him.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::gitlab::{id_at, is_bot_username, merge_request_path};
use super::{Api, MergeRequestRef, PAGE_SIZE, text_at};
use crate::clock::{iso, parse_iso};
use crate::contract::{ApproverView, Forge, ReviewCommentView, ReviewThreadView};

const READ: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      reviewThreads(first: 100) { nodes {
        id isResolved path line diffSide
        comments(first: 100) { nodes { body url createdAt viewerDidAuthor author { __typename login } } }
      } }
    }
  }
}";

const RESOLVE: &str = "mutation($thread: ID!) {
  resolveReviewThread(input: { threadId: $thread }) { thread { id } }
}";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reviews {
    pub approvers: Vec<ApproverView>,
    /// When someone else than the user, bots left out, last did something on it.
    pub colleague_at: Option<String>,
}

impl Reviews {
    /// The approval of the user, as the forge has it.
    pub fn own_approval(&self) -> Option<&ApproverView> {
        self.approvers.iter().find(|approver| approver.is_viewer)
    }
}

fn latest<'a>(dates: impl Iterator<Item = &'a str>) -> Option<String> {
    dates.filter_map(parse_iso).max().map(iso)
}

fn nodes<'a>(value: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    value.pointer(pointer).and_then(Value::as_array).into_iter().flatten()
}

/// `pull` is the pull request of the answer, `activity` the updates of its branch.
pub(super) fn of_github(pull: &Value, activity: &Value, viewer: Option<&str>) -> Reviews {
    let head = pull["headRefOid"].as_str();
    let approvers = nodes(pull, "/latestOpinionatedReviews/nodes")
        .filter(|review| review["state"] == "APPROVED")
        .filter_map(|review| {
            Some(ApproverView {
                login: text_at(review, "/author/login")?,
                is_viewer: review["viewerDidAuthor"] == true,
                is_on_head: review.pointer("/commit/oid").and_then(Value::as_str) == head,
            })
        });
    let is_colleague = |said: &&Value| {
        said["viewerDidAuthor"] != true && said.pointer("/author/__typename").is_some_and(|by| by == "User")
    };
    let said = nodes(pull, "/reviews/nodes")
        .chain(nodes(pull, "/comments/nodes"))
        .chain(nodes(pull, "/reviewThreads/nodes").flat_map(|thread| nodes(thread, "/last/nodes")))
        .filter(is_colleague)
        .filter_map(|said| said["submittedAt"].as_str().or_else(|| said["createdAt"].as_str()));
    let pushed = nodes(activity, "").filter_map(|update| {
        let login = update.pointer("/actor/login")?.as_str()?;
        let is_person = update.pointer("/actor/type").is_some_and(|kind| kind == "User");
        update["timestamp"]
            .as_str()
            .filter(|_| is_person && viewer.is_some_and(|viewer| viewer != login))
    });
    Reviews {
        approvers: approvers.collect(),
        colleague_at: latest(said.chain(pushed)),
    }
}

/// Everything done on a merge request leaves a note, an approval and a push included.
pub(super) fn of_gitlab(
    discussions: &Value,
    approvals: &Value,
    viewer: Option<&str>,
    pushed_at: Option<DateTime<Utc>>,
) -> Reviews {
    let is_colleague = |username: &str| viewer.is_some_and(|viewer| viewer != username) && !is_bot_username(username);
    let approved_at = |approval: &Value| approval["approved_at"].as_str().and_then(parse_iso);
    let approvers = nodes(approvals, "/approved_by").filter_map(|approval| {
        let login = text_at(approval, "/user/username")?;
        Some(ApproverView {
            is_viewer: Some(login.as_str()) == viewer,
            login,
            // An older GitLab does not date an approval: it is taken for one of the last commit.
            is_on_head: approved_at(approval)
                .zip(pushed_at)
                .is_none_or(|(approved, pushed)| approved >= pushed),
        })
    });
    let said = nodes(discussions, "")
        .flat_map(|discussion| nodes(discussion, "/notes"))
        .filter(|note| {
            note.pointer("/author/username")
                .and_then(Value::as_str)
                .is_some_and(is_colleague)
        })
        .filter_map(|note| note["created_at"].as_str());
    let approved = nodes(approvals, "/approved_by")
        .filter(|approval| {
            approval
                .pointer("/user/username")
                .and_then(Value::as_str)
                .is_some_and(is_colleague)
        })
        .filter_map(|approval| approval["approved_at"].as_str());
    Reviews {
        approvers: approvers.collect(),
        colleague_at: latest(said.chain(approved)),
    }
}

/// The text of a comment without what its author hid in it: bots keep their own notes there.
fn visible(body: &str) -> String {
    let mut shown = String::with_capacity(body.len());
    let mut rest = body;
    while let Some((before, hidden)) = rest.split_once("<!--") {
        shown.push_str(before);
        rest = hidden.split_once("-->").map_or("", |(_, after)| after);
    }
    shown.push_str(rest);
    shown.trim().to_owned()
}

/// The threads still open, whole.
pub(super) async fn threads(api: &Api, merge_request: &MergeRequestRef) -> Result<Vec<ReviewThreadView>, String> {
    let found = match merge_request.forge {
        Forge::Github => {
            let (owner, name) = merge_request.project.split_once('/').unwrap_or_default();
            let variables = json!({ "owner": owner, "name": name, "number": merge_request.number });
            github_threads(&api.graphql(READ, variables).await?)
        }
        Forge::Gitlab => {
            let base = merge_request_path(merge_request);
            let viewer = text_at(&api.get("user").await?, "/username");
            let discussions = api.get(&format!("{base}/discussions?per_page={PAGE_SIZE}")).await?;
            let page = text_at(&api.get(&base).await?, "/web_url").unwrap_or_default();
            gitlab_threads(&discussions, &page, viewer.as_deref())
        }
    };
    found.ok_or_else(|| api.unexpected_answer())
}

fn line_at(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|line| u32::try_from(line).ok())
}

fn github_threads(answer: &Value) -> Option<Vec<ReviewThreadView>> {
    let threads = answer
        .pointer("/data/repository/pullRequest/reviewThreads/nodes")?
        .as_array()?;
    let open = threads.iter().filter(|thread| thread["isResolved"] == false);
    open.map(|thread| {
        let comments = nodes(thread, "/comments/nodes").map(|comment| ReviewCommentView {
            author: text_at(comment, "/author/login").unwrap_or_default(),
            is_viewer: comment["viewerDidAuthor"] == true,
            text: visible(comment["body"].as_str().unwrap_or_default()),
            created_at: text_at(comment, "/createdAt"),
        });
        Some(ReviewThreadView {
            id: text_at(thread, "/id")?,
            url: text_at(thread, "/comments/nodes/0/url").unwrap_or_default(),
            path: text_at(thread, "/path"),
            // The number of a removed line is one of the file as it was.
            line: line_at(&thread["line"]).filter(|_| thread["diffSide"] != "LEFT"),
            comments: comments.collect(),
        })
    })
    .collect()
}

fn gitlab_threads(discussions: &Value, page: &str, viewer: Option<&str>) -> Option<Vec<ReviewThreadView>> {
    let is_open = |discussion: &&Value| {
        nodes(discussion, "/notes").any(|note| note["resolvable"] == true && note["resolved"] != true)
    };
    let open = discussions.as_array()?.iter().filter(is_open);
    open.map(|discussion| {
        let first = discussion.pointer("/notes/0")?;
        let written = nodes(discussion, "/notes").filter(|note| note["system"] != true);
        let comments = written.map(|note| {
            let author = text_at(note, "/author/username").unwrap_or_default();
            ReviewCommentView {
                is_viewer: Some(author.as_str()) == viewer,
                author,
                text: visible(note["body"].as_str().unwrap_or_default()),
                created_at: text_at(note, "/created_at"),
            }
        });
        Some(ReviewThreadView {
            id: text_at(discussion, "/id")?,
            url: format!("{page}#note_{}", id_at(first, "/id")?),
            path: text_at(first, "/position/new_path"),
            line: line_at(&first["position"]["new_line"]),
            comments: comments.collect(),
        })
    })
    .collect()
}

pub(super) async fn resolve(api: &Api, merge_request: &MergeRequestRef, thread_id: &str) -> Result<(), String> {
    match merge_request.forge {
        Forge::Github => drop(api.graphql(RESOLVE, json!({ "thread": thread_id })).await?),
        Forge::Gitlab => {
            let path = format!("{}/discussions/{thread_id}", merge_request_path(merge_request));
            api.call("PUT", &path, Some(json!({ "resolved": true }))).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approver(login: &str, is_viewer: bool, is_on_head: bool) -> ApproverView {
        ApproverView {
            login: login.to_owned(),
            is_viewer,
            is_on_head,
        }
    }

    #[test]
    fn tells_who_approves_on_github_and_when_a_colleague_last_did_something() {
        let by = |kind: &str, date: &str| json!({ "createdAt": date, "viewerDidAuthor": false, "author": { "__typename": kind } });
        let pull = json!({
            "headRefOid": "new",
            "latestOpinionatedReviews": { "nodes": [
                { "state": "APPROVED", "author": { "login": "sam" }, "commit": { "oid": "new" } },
                { "state": "APPROVED", "viewerDidAuthor": true, "author": { "login": "jane" }, "commit": { "oid": "old" } },
                { "state": "CHANGES_REQUESTED", "author": { "login": "bob" }, "commit": { "oid": "new" } }
            ] },
            "reviews": { "nodes": [{ "submittedAt": "2026-01-01T10:00:00Z", "author": { "__typename": "User" } }] },
            "comments": { "nodes": [by("Bot", "2026-01-05T10:00:00Z"), by("User", "2026-01-02T10:00:00Z")] },
            "reviewThreads": { "nodes": [{ "last": { "nodes": [
                { "createdAt": "2026-01-06T10:00:00Z", "viewerDidAuthor": true, "author": { "__typename": "User" } }
            ] } }] }
        });
        let reviews = of_github(&pull, &Value::Null, Some("jane"));
        assert_eq!(
            reviews.approvers,
            [approver("sam", false, true), approver("jane", true, false)]
        );
        assert_eq!(reviews.colleague_at.as_deref(), Some("2026-01-02T10:00:00.000Z"));
        let push = |login: &str, date: &str| json!({ "timestamp": date, "actor": { "login": login, "type": "User" } });
        let activity = json!([
            push("sam", "2026-01-03T10:00:00Z"),
            push("jane", "2026-01-04T10:00:00Z")
        ]);
        let reviews = of_github(&pull, &activity, Some("jane"));
        assert_eq!(reviews.colleague_at.as_deref(), Some("2026-01-03T10:00:00.000Z"));
    }

    #[test]
    fn tells_who_approves_on_gitlab_and_when_a_colleague_last_did_something() {
        let note = |username: &str, date: &str| json!({ "notes": [{ "created_at": date, "author": { "username": username } }] });
        let discussions = json!([
            note("sam", "2026-01-02T10:00:00.000Z"),
            note("jane", "2026-01-03T10:00:00.000Z"),
            note("coderabbitai", "2026-01-04T10:00:00.000Z")
        ]);
        let approvals = json!({ "approved_by": [
            { "user": { "username": "jane" }, "approved_at": "2026-01-01T00:00:00.000Z" },
            { "user": { "username": "bob" } }
        ] });
        let pushed_at = parse_iso("2026-01-02T00:00:00Z");
        let reviews = of_gitlab(&discussions, &approvals, Some("jane"), pushed_at);
        assert_eq!(
            reviews.approvers,
            [approver("jane", true, false), approver("bob", false, true)]
        );
        assert_eq!(reviews.colleague_at.as_deref(), Some("2026-01-02T10:00:00.000Z"));
    }

    #[test]
    fn reads_the_open_threads_of_both_forges_whole() {
        let github = json!({ "data": { "repository": { "pullRequest": { "reviewThreads": { "nodes": [
            { "id": "T1", "isResolved": false, "path": "src/a.rs", "line": 4, "diffSide": "RIGHT", "comments": { "nodes": [
                { "body": "Why?<!-- a note for bots -->", "url": "https://github.com/c/s/pull/1#r1",
                  "createdAt": "2026-01-01T10:00:00Z", "viewerDidAuthor": false, "author": { "login": "sam" } },
                { "body": "Because.", "url": "u", "createdAt": null, "viewerDidAuthor": true, "author": { "login": "jane" } }
            ] } },
            { "id": "T2", "isResolved": true, "comments": { "nodes": [] } },
            { "id": "T3", "isResolved": false, "path": "src/a.rs", "line": 9, "diffSide": "LEFT", "comments": { "nodes": [] } }
        ] } } } } });
        let threads = github_threads(&github).expect("threads");
        let gitlab = json!([
            { "id": "T1", "notes": [
                { "id": 11, "body": "Why?<!-- a note for bots -->", "resolvable": true, "resolved": false,
                  "created_at": "2026-01-01T10:00:00Z", "author": { "username": "sam" },
                  "position": { "new_path": "src/a.rs", "new_line": 4 } },
                { "id": 12, "body": "changed this line", "system": true, "author": { "username": "sam" } },
                { "id": 13, "body": "Because.", "resolvable": true, "resolved": false, "author": { "username": "jane" } }
            ] },
            { "id": "T2", "notes": [{ "id": 14, "body": "ok", "resolvable": true, "resolved": true }] },
            { "id": "T4", "notes": [{ "id": 15, "body": "hello", "resolvable": false }] }
        ]);
        let mut expected = ReviewThreadView {
            id: "T1".to_owned(),
            url: "https://github.com/c/s/pull/1#r1".to_owned(),
            path: Some("src/a.rs".to_owned()),
            line: Some(4),
            comments: vec![
                ReviewCommentView {
                    author: "sam".to_owned(),
                    is_viewer: false,
                    text: "Why?".to_owned(),
                    created_at: Some("2026-01-01T10:00:00Z".to_owned()),
                },
                ReviewCommentView {
                    author: "jane".to_owned(),
                    is_viewer: true,
                    text: "Because.".to_owned(),
                    created_at: None,
                },
            ],
        };
        assert_eq!(threads[0], expected);
        assert_eq!((threads.len(), threads[1].line), (2, None));
        expected.url = "https://gitlab.com/c/s/-/merge_requests/1#note_11".to_owned();
        let page = "https://gitlab.com/c/s/-/merge_requests/1";
        assert_eq!(gitlab_threads(&gitlab, page, Some("jane")), Some(vec![expected]));
    }
}
