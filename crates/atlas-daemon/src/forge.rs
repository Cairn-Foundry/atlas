// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The forges Atlas reads merge requests from, GitHub and GitLab, through the `gh` and `glab`
//! tools already set up on the machine: Atlas keeps no token of its own.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clock::parse_iso;
use crate::contract::{FileChange, Forge, MergeRequestState, PipelineState};
use crate::language::tr;
use crate::risk::is_test;
use crate::tools::{first_line, run_tool};

/// A forge tool that has not answered by then waits for something it will never get, such as a login.
const CLI_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest text of a thread kept for the brief: the agent reads the whole thread on the forge.
const THREAD_EXCERPT_CHARS: usize = 600;
/// Threads and jobs read per merge request: a merge request with more is read in part.
const PAGE_SIZE: u32 = 100;

/// Where a merge request lives, as its link says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRequestRef {
    pub forge: Forge,
    /// Host of the forge, a self-hosted one included.
    pub host: String,
    /// Path of the project on the forge: `owner/repo` on GitHub, `group/subgroup/project` on GitLab.
    pub project: String,
    pub number: u64,
}

/// The merge request a link points to, none when it is not a merge request of a forge Atlas knows.
/// A fragment or a query after the number (a link to one comment) still names the merge request.
pub fn parse_merge_request_url(url: &str) -> Option<MergeRequestRef> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.split(['#', '?']).next()?;
    let (host, path) = rest.split_once('/')?;
    let segments: Vec<&str> = path.split('/').filter(|segment| !segment.is_empty()).collect();
    let number_at = |index: usize| segments.get(index)?.parse::<u64>().ok().filter(|number| *number > 0);
    // GitLab marks the end of the project path with `-`, which no project name can be.
    if let Some(dash) = segments.iter().position(|segment| *segment == "-") {
        if segments.get(dash + 1) == Some(&"merge_requests") && dash > 1 {
            return Some(MergeRequestRef {
                forge: Forge::Gitlab,
                host: host.to_owned(),
                project: segments[..dash].join("/"),
                number: number_at(dash + 2)?,
            });
        }
        return None;
    }
    if segments.len() >= 4 && segments[2] == "pull" {
        return Some(MergeRequestRef {
            forge: Forge::Github,
            host: host.to_owned(),
            project: format!("{}/{}", segments[0], segments[1]),
            number: number_at(3)?,
        });
    }
    None
}

/// Every merge request link of a free text, in order and once each, such as the links a ship step hands over.
pub fn merge_request_urls(text: &str) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    for word in text
        .split(|character: char| character.is_whitespace() || matches!(character, ',' | ';' | '<' | '>' | '(' | ')'))
    {
        let word = word.trim_matches(|character: char| matches!(character, '.' | '"' | '\'' | '`' | '[' | ']' | '*'));
        if parse_merge_request_url(word).is_some() && !urls.iter().any(|known| known == word) {
            urls.push(word.to_owned());
        }
    }
    urls
}

/// An open thread of a merge request, with what the brief and the bookkeeping of answers need.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeThread {
    /// Id the forge answers the thread by.
    pub id: String,
    pub url: String,
    pub author: String,
    /// The first comment, cut short.
    pub excerpt: String,
    pub path: Option<String>,
    pub line: Option<u64>,
    /// Id of the last comment: a thread whose last comment is the agent's answer waits for nobody.
    pub last_note_id: String,
    pub last_note_at: String,
    /// The comments, in order, the oldest of a very long thread left out; empty in a thread saved by an earlier version.
    #[serde(default)]
    pub notes: Vec<ThreadNote>,
}

/// What of a comment tells whether its thread still waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadNote {
    pub id: String,
    /// Written by the account `gh` or `glab` is signed in with, which the agent answers through.
    pub is_viewer: bool,
    pub is_bot: bool,
    /// Older than the last push; false when a date is unknown, which keeps the thread waiting.
    pub is_before_push: bool,
}

/// A job of the pipeline that failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedJob {
    pub name: String,
    pub url: Option<String>,
}

/// A merge request as its forge shows it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeReading {
    pub title: String,
    pub state: MergeRequestState,
    /// Last commit of the source branch.
    pub head_sha: String,
    pub pipeline: PipelineState,
    pub failed_jobs: Vec<FailedJob>,
    /// The threads still open; resolved ones are left out.
    pub threads: Vec<ForgeThread>,
}

pub type ForgeFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// What Atlas asks a forge. The real one runs `gh` or `glab`; the tests hand a fake.
pub trait ForgeClient: Send + Sync {
    fn read(&self, merge_request: MergeRequestRef) -> ForgeFuture<ForgeReading>;
    /// Posts `body` as an answer in the thread; returns the id of the new comment.
    fn reply(&self, merge_request: MergeRequestRef, thread_id: String, body: String) -> ForgeFuture<String>;
    fn changes(&self, merge_request: MergeRequestRef) -> ForgeFuture<Changes>;
    /// Merges at `head_sha`, and only there: the forge refuses if something was pushed since. A
    /// draft is marked ready first.
    fn merge(&self, merge_request: MergeRequestRef, head_sha: String, is_draft: bool) -> ForgeFuture<()>;
    /// The open issues of a project assigned to the master.
    fn issues(&self, project: ForgeProject) -> ForgeFuture<Vec<ForgeIssue>>;
    /// The open merge requests of a project, drafts apart, assigned to the master or that wait for
    /// his review.
    fn assigned(&self, project: ForgeProject) -> ForgeFuture<Vec<AssignedMergeRequest>>;
}

/// A merge request someone gave to the master.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignedMergeRequest {
    /// `shop#7` on GitHub, `shop!7` on GitLab.
    pub reference: String,
    /// Where it comes from, as the master reads it.
    pub label: String,
    pub url: String,
    pub author: String,
    pub head_sha: String,
    pub updated_at: String,
}

/// A project on its forge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeProject {
    pub forge: Forge,
    pub host: String,
    pub path: String,
}

/// An issue, in the words of whoever wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeIssue {
    pub title: String,
    pub body: String,
    pub url: String,
    /// Where it comes from, as the master reads it.
    pub label: String,
}

/// The project a git remote points to, none when its host does not say which forge it is.
pub fn parse_remote(url: &str) -> Option<ForgeProject> {
    let (host, path) = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?,
        None => url.split_once(':')?,
    };
    let host = host.rsplit('@').next()?;
    // The port of SSH is not the one of the API.
    let host = if url.starts_with("ssh://") {
        host.split(':').next()?
    } else {
        host
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let forge = if host.contains("github") {
        Forge::Github
    } else if host.contains("gitlab") {
        Forge::Gitlab
    } else {
        return None;
    };
    path.contains('/').then(|| ForgeProject {
        forge,
        host: host.to_owned(),
        path: path.to_owned(),
    })
}

fn parse_issues(answer: &Value, project: &ForgeProject) -> Option<Vec<ForgeIssue>> {
    let (list, name, number, body, url) = match project.forge {
        Forge::Github => (answer.get("items")?, "GitHub", "number", "body", "html_url"),
        Forge::Gitlab => (answer, "GitLab", "iid", "description", "web_url"),
    };
    list.as_array()?
        .iter()
        .map(|issue| {
            Some(ForgeIssue {
                title: issue["title"].as_str()?.to_owned(),
                body: issue[body].as_str().unwrap_or_default().to_owned(),
                url: issue[url].as_str()?.to_owned(),
                label: format!("{name}, {}#{}", project.path, issue[number].as_u64()?),
            })
        })
        .collect()
}

/// Those of the open merge requests that name `viewer` as assignee or reviewer. A review asked of a
/// whole team names nobody.
fn parse_assigned(answer: &Value, viewer: &str, project: &ForgeProject) -> Option<Vec<AssignedMergeRequest>> {
    let (forge, mark, number, url, author, login, reviewers, head) = match project.forge {
        Forge::Github => (
            "GitHub",
            '#',
            "number",
            "html_url",
            "user",
            "login",
            "requested_reviewers",
            "/head/sha",
        ),
        Forge::Gitlab => (
            "GitLab",
            '!',
            "iid",
            "web_url",
            "author",
            "username",
            "reviewers",
            "/sha",
        ),
    };
    let is_for_viewer = |merge_request: &&Value| {
        let people = ["assignees", reviewers].map(|role| merge_request[role].as_array());
        merge_request["draft"] != true
            && people
                .into_iter()
                .flatten()
                .flatten()
                .any(|person| person[login] == viewer)
    };
    let name = project.path.rsplit('/').next().unwrap_or(&project.path);
    answer
        .as_array()?
        .iter()
        .filter(is_for_viewer)
        .map(|merge_request| {
            let number = merge_request[number].as_u64()?;
            Some(AssignedMergeRequest {
                reference: format!("{name}{mark}{number}"),
                label: format!("{forge}, {}{mark}{number}", project.path),
                url: merge_request[url].as_str()?.to_owned(),
                author: merge_request[author][login].as_str().unwrap_or_default().to_owned(),
                head_sha: text_at(merge_request, head)?,
                updated_at: merge_request["updated_at"].as_str()?.to_owned(),
            })
        })
        .collect()
}

/// What a merge request changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    pub files: Vec<FileChange>,
    /// False when there are more files than Atlas reads.
    pub is_whole: bool,
}

impl Changes {
    fn new(files: Vec<FileChange>) -> Self {
        Self {
            is_whole: files.len() < PAGE_SIZE as usize,
            files,
        }
    }
}

/// The lines a patch adds and removes.
fn count_lines(patch: &str) -> (u32, u32) {
    let count = |sign: char| {
        let lines = patch.lines().filter(|line| line.starts_with(sign)).count();
        u32::try_from(lines).unwrap_or(u32::MAX)
    };
    (count('+'), count('-'))
}

fn parse_github_changes(answer: &Value) -> Option<Changes> {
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

fn parse_gitlab_changes(answer: &Value) -> Option<Changes> {
    let files = answer.as_array()?.iter().map(|file| {
        let path = file["new_path"].as_str()?.to_owned();
        // A diff GitLab holds back comes empty.
        let patch = text_at(file, "/diff").filter(|diff| !diff.is_empty());
        let (added, removed) = patch.as_deref().map_or((0, 0), count_lines);
        Some(FileChange {
            is_test: is_test(&path),
            previous_path: text_at(file, "/old_path").filter(|previous| *previous != path),
            path,
            added,
            removed,
            patch,
        })
    });
    Some(Changes::new(files.collect::<Option<_>>()?))
}

const GITHUB_READY: &str = "mutation($id: ID!) {
  markPullRequestReadyForReview(input: { pullRequestId: $id }) { pullRequest { id } }
}";

/// How a repository lets its pull requests be merged, the first it allows of the ones that keep the
/// most of the history.
fn github_merge_method(repository: &Value) -> &'static str {
    [
        ("allow_merge_commit", "merge"),
        ("allow_squash_merge", "squash"),
        ("allow_rebase_merge", "rebase"),
    ]
    .into_iter()
    .find_map(|(key, method)| (repository[key] == true).then_some(method))
    .unwrap_or("merge")
}

async fn merge_github(
    environment: &[(String, String)],
    merge_request: &MergeRequestRef,
    head_sha: &str,
    is_draft: bool,
) -> Result<(), String> {
    let host = merge_request.host.as_str();
    let repository_path = format!("repos/{}", merge_request.project);
    let pull_path = format!("{repository_path}/pulls/{}", merge_request.number);
    let read =
        |path: String| async move { run_cli(environment, "gh", &["api", "--hostname", host, &path], None).await };
    if is_draft {
        let pull = read(pull_path.clone()).await?;
        let id = text_at(&pull, "/node_id").ok_or_else(|| unexpected_answer("gh"))?;
        let request = json!({ "query": GITHUB_READY, "variables": { "id": id } });
        run_github(environment, merge_request, &request).await?;
    }
    let method = github_merge_method(&read(repository_path).await?);
    let request = json!({ "sha": head_sha, "merge_method": method });
    let path = format!("{pull_path}/merge");
    let args = ["api", "--hostname", host, "-X", "PUT", &path, "--input", "-"];
    run_cli(environment, "gh", &args, Some(request.to_string())).await?;
    Ok(())
}

/// The title of a draft on GitLab without what makes it one.
fn without_draft_prefix(title: &str) -> &str {
    let mut title = title.trim();
    for prefix in ["Draft:", "[Draft]", "(Draft)"] {
        let start = title.get(..prefix.len());
        if start.is_some_and(|start| start.eq_ignore_ascii_case(prefix)) {
            title = title[prefix.len()..].trim_start();
        }
    }
    title
}

async fn merge_gitlab(
    environment: &[(String, String)],
    merge_request: &MergeRequestRef,
    head_sha: &str,
    is_draft: bool,
) -> Result<(), String> {
    let host = merge_request.host.as_str();
    let path = format!(
        "{}/merge_requests/{}",
        gitlab_project(merge_request),
        merge_request.number
    );
    let put = |path: String, request: Value| async move {
        let args = [
            "api",
            "--hostname",
            host,
            "-X",
            "PUT",
            &path,
            "--input",
            "-",
            "-H",
            "Content-Type: application/json",
        ];
        run_cli(environment, "glab", &args, Some(request.to_string())).await
    };
    if is_draft {
        let details = run_cli(environment, "glab", &["api", "--hostname", host, &path], None).await?;
        let title = text_at(&details, "/title").ok_or_else(|| unexpected_answer("glab"))?;
        put(path.clone(), json!({ "title": without_draft_prefix(&title) })).await?;
    }
    put(format!("{path}/merge"), json!({ "sha": head_sha })).await?;
    Ok(())
}

/// The forge tools of the machine, run with the environment the agents get.
pub struct CliForge {
    pub environment: Vec<(String, String)>,
}

impl ForgeClient for CliForge {
    fn read(&self, merge_request: MergeRequestRef) -> ForgeFuture<ForgeReading> {
        let environment = self.environment.clone();
        Box::pin(async move {
            match merge_request.forge {
                Forge::Github => read_github(&environment, &merge_request).await,
                Forge::Gitlab => read_gitlab(&environment, &merge_request).await,
            }
        })
    }

    fn reply(&self, merge_request: MergeRequestRef, thread_id: String, body: String) -> ForgeFuture<String> {
        let environment = self.environment.clone();
        Box::pin(async move {
            match merge_request.forge {
                Forge::Github => {
                    let request = json!({
                        "query": GITHUB_REPLY,
                        "variables": { "thread": thread_id, "body": body },
                    });
                    let answer = run_github(&environment, &merge_request, &request).await?;
                    text_at(&answer, "/data/addPullRequestReviewThreadReply/comment/id")
                        .ok_or_else(|| unexpected_answer("gh"))
                }
                Forge::Gitlab => {
                    let path = format!(
                        "{}/merge_requests/{}/discussions/{thread_id}/notes",
                        gitlab_project(&merge_request),
                        merge_request.number
                    );
                    let request = json!({ "body": body });
                    let answer = run_cli(
                        &environment,
                        "glab",
                        &[
                            "api",
                            "--hostname",
                            &merge_request.host,
                            "-X",
                            "POST",
                            &path,
                            "--input",
                            "-",
                            "-H",
                            "Content-Type: application/json",
                        ],
                        Some(request.to_string()),
                    )
                    .await?;
                    id_at(&answer, "/id").ok_or_else(|| unexpected_answer("glab"))
                }
            }
        })
    }

    fn changes(&self, merge_request: MergeRequestRef) -> ForgeFuture<Changes> {
        let environment = self.environment.clone();
        Box::pin(async move {
            let MergeRequestRef {
                host, project, number, ..
            } = &merge_request;
            let (program, path, parse): (_, _, fn(&Value) -> Option<Changes>) = match merge_request.forge {
                Forge::Github => (
                    "gh",
                    format!("repos/{project}/pulls/{number}/files?per_page={PAGE_SIZE}"),
                    parse_github_changes,
                ),
                Forge::Gitlab => (
                    "glab",
                    format!(
                        "{}/merge_requests/{number}/diffs?per_page={PAGE_SIZE}",
                        gitlab_project(&merge_request)
                    ),
                    parse_gitlab_changes,
                ),
            };
            let answer = run_cli(&environment, program, &["api", "--hostname", host, &path], None).await?;
            parse(&answer).ok_or_else(|| unexpected_answer(program))
        })
    }

    fn merge(&self, merge_request: MergeRequestRef, head_sha: String, is_draft: bool) -> ForgeFuture<()> {
        let environment = self.environment.clone();
        Box::pin(async move {
            match merge_request.forge {
                Forge::Github => merge_github(&environment, &merge_request, &head_sha, is_draft).await,
                Forge::Gitlab => merge_gitlab(&environment, &merge_request, &head_sha, is_draft).await,
            }
        })
    }

    fn issues(&self, project: ForgeProject) -> ForgeFuture<Vec<ForgeIssue>> {
        let environment = self.environment.clone();
        Box::pin(async move {
            let (program, path) = match project.forge {
                Forge::Github => (
                    "gh",
                    format!(
                        "search/issues?q=repo:{}+is:issue+is:open+assignee:@me&per_page={PAGE_SIZE}",
                        project.path
                    ),
                ),
                Forge::Gitlab => (
                    "glab",
                    format!(
                        "projects/{}/issues?state=opened&scope=assigned_to_me&per_page={PAGE_SIZE}",
                        project.path.replace('/', "%2F")
                    ),
                ),
            };
            let answer = run_cli(
                &environment,
                program,
                &["api", "--hostname", &project.host, &path],
                None,
            )
            .await?;
            parse_issues(&answer, &project).ok_or_else(|| unexpected_answer(program))
        })
    }

    fn assigned(&self, project: ForgeProject) -> ForgeFuture<Vec<AssignedMergeRequest>> {
        let environment = self.environment.clone();
        Box::pin(async move {
            // The list says who each merge request is for: one call for a project, where the search
            // of GitHub takes one per role and refuses more than a few of them a minute.
            let (program, login, path) = match project.forge {
                Forge::Github => (
                    "gh",
                    "/login",
                    format!(
                        "repos/{}/pulls?state=open&sort=updated&direction=desc&per_page={PAGE_SIZE}",
                        project.path
                    ),
                ),
                Forge::Gitlab => (
                    "glab",
                    "/username",
                    format!(
                        "projects/{}/merge_requests?state=opened&order_by=updated_at&sort=desc&per_page={PAGE_SIZE}",
                        project.path.replace('/', "%2F")
                    ),
                ),
            };
            let host = project.host.as_str();
            let user = run_cli(&environment, program, &["api", "--hostname", host, "user"], None).await?;
            let viewer = text_at(&user, login).ok_or_else(|| unexpected_answer(program))?;
            let answer = run_cli(&environment, program, &["api", "--hostname", host, &path], None).await?;
            parse_assigned(&answer, &viewer, &project).ok_or_else(|| unexpected_answer(program))
        })
    }
}

fn unexpected_answer(tool: &str) -> String {
    tr!("réponse inattendue de {tool}", "unexpected answer from {tool}")
}

/// Runs a forge tool and returns what it printed, or why it failed in the words of the tool.
async fn run_cli(
    environment: &[(String, String)],
    program: &str,
    args: &[&str],
    stdin: Option<String>,
) -> Result<Value, String> {
    let output = run_tool(environment, program, args, stdin, CLI_TIMEOUT).await?;
    if !output.status.success() {
        let detail = first_line(&output);
        return Err(tr!("{program} a échoué : {detail}", "{program} failed: {detail}"));
    }
    serde_json::from_slice(&output.stdout).map_err(|_| unexpected_answer(program))
}

const GITHUB_READ: &str = "query($owner: String!, $name: String!, $number: Int!) {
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

const GITHUB_REPLY: &str = "mutation($thread: ID!, $body: String!) {
  addPullRequestReviewThreadReply(input: { pullRequestReviewThreadId: $thread, body: $body }) { comment { id } }
}";

/// A GraphQL request through `gh api`, its body on stdin so no free text goes through a command line.
async fn run_github(
    environment: &[(String, String)],
    merge_request: &MergeRequestRef,
    request: &Value,
) -> Result<Value, String> {
    let answer = run_cli(
        environment,
        "gh",
        &["api", "graphql", "--hostname", &merge_request.host, "--input", "-"],
        Some(request.to_string()),
    )
    .await?;
    if let Some(message) = text_at(&answer, "/errors/0/message") {
        return Err(tr!("gh a échoué : {message}", "gh failed: {message}"));
    }
    Ok(answer)
}

async fn read_github(
    environment: &[(String, String)],
    merge_request: &MergeRequestRef,
) -> Result<ForgeReading, String> {
    let (owner, name) = merge_request.project.split_once('/').unwrap_or_default();
    let request = json!({
        "query": GITHUB_READ,
        "variables": { "owner": owner, "name": name, "number": merge_request.number },
    });
    let answer = run_github(environment, merge_request, &request).await?;
    let activity = read_github_activity(environment, merge_request, &answer).await?;
    parse_github(&answer, &activity).ok_or_else(|| unexpected_answer("gh"))
}

/// The latest updates of the source branch, which only the REST API dates.
async fn read_github_activity(
    environment: &[(String, String)],
    merge_request: &MergeRequestRef,
    answer: &Value,
) -> Result<Value, String> {
    let pull = "/data/repository/pullRequest";
    let repository = text_at(answer, &format!("{pull}/headRepository/nameWithOwner"));
    let branch = text_at(answer, &format!("{pull}/headRefName"));
    let Some((repository, branch)) = repository.zip(branch) else {
        return Ok(Value::Null);
    };
    let path = format!("repos/{repository}/activity");
    let branch = format!("ref=refs/heads/{branch}");
    let per_page = format!("per_page={PAGE_SIZE}");
    let args = [
        "api",
        "--hostname",
        &merge_request.host,
        "-X",
        "GET",
        &path,
        "-f",
        &branch,
        "-f",
        &per_page,
    ];
    activity_or_undated(merge_request, run_cli(environment, "gh", &args, None).await)
}

/// An activity GitHub does not find (deleted fork, older GitHub Enterprise) leaves the push undated and
/// the rest still followed. Any other failure fails the reading: undated, an answered thread would wake
/// the agent again.
fn activity_or_undated(merge_request: &MergeRequestRef, activity: Result<Value, String>) -> Result<Value, String> {
    match activity {
        Err(error) if error.contains("(HTTP 404)") => {
            let MergeRequestRef { project, number, .. } = merge_request;
            tracing::warn!("{project}#{number}: {error}");
            Ok(Value::Null)
        }
        activity => activity,
    }
}

fn text_at(value: &Value, pointer: &str) -> Option<String> {
    value.pointer(pointer)?.as_str().map(str::to_owned)
}

/// An id GitLab writes as a number and GitHub as a string, read as text.
fn id_at(value: &Value, pointer: &str) -> Option<String> {
    match value.pointer(pointer)? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn excerpt(body: &str) -> String {
    let body = body.trim();
    match body.char_indices().nth(THREAD_EXCERPT_CHARS) {
        Some((cut, _)) => format!("{}...", &body[..cut]),
        None => body.to_owned(),
    }
}

fn is_before(created_at: Option<&str>, pushed_at: Option<DateTime<Utc>>) -> bool {
    created_at
        .and_then(parse_iso)
        .zip(pushed_at)
        .is_some_and(|(created, pushed)| created < pushed)
}

fn parse_github(answer: &Value, activity: &Value) -> Option<ForgeReading> {
    let pull = answer.pointer("/data/repository/pullRequest")?;
    let state = match (pull["state"].as_str()?, pull["isDraft"].as_bool().unwrap_or(false)) {
        ("MERGED", _) => MergeRequestState::Merged,
        ("CLOSED", _) => MergeRequestState::Closed,
        (_, true) => MergeRequestState::Draft,
        _ => MergeRequestState::Open,
    };
    let checks = pull
        .pointer("/commits/nodes/0/commit/statusCheckRollup/contexts/nodes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut is_running = false;
    let mut is_canceled = false;
    let mut failed_jobs = Vec::new();
    for check in &checks {
        let (name, outcome, url) = if check["__typename"] == "StatusContext" {
            let state = check["state"].as_str().unwrap_or_default();
            let outcome = match state {
                "PENDING" | "EXPECTED" => "RUNNING",
                "FAILURE" | "ERROR" => "FAILURE",
                _ => "SUCCESS",
            };
            (check["context"].as_str(), outcome, check["targetUrl"].as_str())
        } else {
            let outcome = if check["status"].as_str() != Some("COMPLETED") {
                "RUNNING"
            } else {
                match check["conclusion"].as_str().unwrap_or_default() {
                    "FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED" => "FAILURE",
                    "CANCELLED" => "CANCELLED",
                    _ => "SUCCESS",
                }
            };
            (check["name"].as_str(), outcome, check["detailsUrl"].as_str())
        };
        match outcome {
            "RUNNING" => is_running = true,
            "CANCELLED" => is_canceled = true,
            "FAILURE" => failed_jobs.push(FailedJob {
                name: name.unwrap_or_default().to_owned(),
                url: url.map(str::to_owned),
            }),
            _ => {}
        }
    }
    let pipeline = if checks.is_empty() {
        PipelineState::None
    } else if is_running {
        PipelineState::Running
    } else if !failed_jobs.is_empty() {
        PipelineState::Failed
    } else if is_canceled {
        PipelineState::Canceled
    } else {
        PipelineState::Success
    };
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
        // A job that failed while others still run is reported with the rest, once all are done.
        failed_jobs: if pipeline == PipelineState::Failed {
            failed_jobs
        } else {
            Vec::new()
        },
        threads,
    })
}

/// The project as GitLab's API names it: its path, encoded.
fn gitlab_project(merge_request: &MergeRequestRef) -> String {
    format!("projects/{}", merge_request.project.replace('/', "%2F"))
}

async fn read_gitlab(
    environment: &[(String, String)],
    merge_request: &MergeRequestRef,
) -> Result<ForgeReading, String> {
    let host = merge_request.host.as_str();
    let base = format!(
        "{}/merge_requests/{}",
        gitlab_project(merge_request),
        merge_request.number
    );
    let get =
        |path: String| async move { run_cli(environment, "glab", &["api", "--hostname", host, &path], None).await };
    let details = get(base.clone()).await?;
    let discussions = get(format!("{base}/discussions?per_page={PAGE_SIZE}")).await?;
    let pipeline_id = details.pointer("/head_pipeline/id").and_then(Value::as_u64);
    let is_failed = details.pointer("/head_pipeline/status").and_then(Value::as_str) == Some("failed");
    let jobs = match pipeline_id.filter(|_| is_failed) {
        Some(id) => Some(
            get(format!(
                "{}/pipelines/{id}/jobs?scope[]=failed&per_page={PAGE_SIZE}",
                gitlab_project(merge_request)
            ))
            .await?,
        ),
        None => None,
    };
    let user = run_cli(environment, "glab", &["api", "--hostname", host, "user"], None).await?;
    let viewer = text_at(&user, "/username");
    let versions = get(format!("{base}/versions?per_page={PAGE_SIZE}")).await?;
    parse_gitlab(&details, &discussions, jobs.as_ref(), viewer.as_deref(), &versions)
        .ok_or_else(|| unexpected_answer("glab"))
}

/// GitLab's API does not flag bots: its token and service accounts are told by their names.
fn is_bot_username(username: &str) -> bool {
    let is_token = (username.starts_with("project_") || username.starts_with("group_")) && username.contains("_bot");
    is_token
        || ["[bot]", "-bot", "_bot"]
            .iter()
            .any(|suffix| username.ends_with(suffix))
        || username.starts_with("coderabbit")
}

fn parse_gitlab(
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
    // A version is made by each push to the source branch.
    let pushed_at = versions
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|version| parse_iso(version["created_at"].as_str()?))
        .max();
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
    Some(ForgeReading {
        title: details["title"].as_str()?.to_owned(),
        state,
        head_sha,
        pipeline,
        failed_jobs,
        threads,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{MergeRequestRecord, ThreadAnswer};

    #[test]
    fn finds_the_project_of_a_remote_whatever_its_spelling() {
        let project = |forge, host: &str, path: &str| {
            Some(ForgeProject {
                forge,
                host: host.to_owned(),
                path: path.to_owned(),
            })
        };
        for url in [
            "git@github.com:team/shop.git",
            "https://github.com/team/shop",
            "ssh://git@github.com:22/team/shop.git",
        ] {
            assert_eq!(
                parse_remote(url),
                project(Forge::Github, "github.com", "team/shop"),
                "{url}"
            );
        }
        assert_eq!(
            parse_remote("https://gitlab.example.com:8443/team/web/shop.git"),
            project(Forge::Gitlab, "gitlab.example.com:8443", "team/web/shop")
        );
        assert_eq!(parse_remote("/srv/git/shop.git"), None);
        assert_eq!(parse_remote("git@example.com:team/shop.git"), None);
    }

    #[test]
    fn reads_the_issues_of_both_forges() {
        let read = |remote: &str, answer: &Value| parse_issues(answer, &parse_remote(remote).expect("project"));
        let issue = |label: &str, body: &str, url: &str| ForgeIssue {
            title: "Bug".to_owned(),
            body: body.to_owned(),
            url: url.to_owned(),
            label: label.to_owned(),
        };
        let url = "https://github.com/team/shop/issues/12";
        let answer = json!({ "items": [{ "number": 12, "title": "Bug", "body": null, "html_url": url }] });
        assert_eq!(
            read("git@github.com:team/shop.git", &answer),
            Some(vec![issue("GitHub, team/shop#12", "", url)])
        );
        let url = "https://gitlab.com/team/shop/-/issues/3";
        let answer = json!([{ "iid": 3, "title": "Bug", "description": "Slow", "web_url": url }]);
        let gitlab = "git@gitlab.com:team/shop.git";
        assert_eq!(
            read(gitlab, &answer),
            Some(vec![issue("GitLab, team/shop#3", "Slow", url)])
        );
        assert_eq!(read(gitlab, &json!({ "message": "404" })), None);
    }

    #[test]
    fn keeps_the_merge_requests_given_to_the_viewer() {
        let read = |remote: &str, answer: &Value| {
            let project = parse_remote(remote).expect("project");
            parse_assigned(answer, "jane", &project).map(|found| {
                let names = found
                    .into_iter()
                    .map(|found| (found.reference, found.author, found.head_sha));
                names.collect::<Vec<_>>()
            })
        };
        let kept = |reference: &str| (reference.to_owned(), "john".to_owned(), "abc".to_owned());
        let (jane, john) = (json!({ "login": "jane" }), json!({ "login": "john" }));
        let pull = |number: u64, assignees: Value, reviewers: Value, is_draft: bool| {
            json!({ "number": number, "html_url": format!("https://github.com/team/shop/pull/{number}"),
                "user": john, "head": { "sha": "abc" }, "draft": is_draft, "updated_at": "2026-01-01T10:00:00Z",
                "assignees": assignees, "requested_reviewers": reviewers })
        };
        let answer = json!([
            pull(1, json!([jane]), json!([]), false),
            pull(2, json!([]), json!([john, jane]), false),
            pull(3, json!([john]), json!([john]), false),
            pull(4, json!([jane]), json!([]), true),
        ]);
        let github = "git@github.com:team/shop.git";
        assert_eq!(read(github, &answer), Some(vec![kept("shop#1"), kept("shop#2")]));
        let answer = json!([{ "iid": 7, "web_url": "https://gitlab.com/team/shop/-/merge_requests/7",
            "author": { "username": "john" }, "sha": "abc", "draft": false, "updated_at": "2026-01-01T10:00:00Z",
            "assignees": [], "reviewers": [{ "username": "jane" }] }]);
        assert_eq!(
            read("git@gitlab.com:team/shop.git", &answer),
            Some(vec![kept("shop!7")])
        );
        assert_eq!(read(github, &json!({ "message": "Not Found" })), None);
    }

    #[test]
    fn recognises_a_pull_request_and_a_merge_request() {
        assert_eq!(
            parse_merge_request_url("https://github.com/cairn/atlas/pull/42/files"),
            Some(MergeRequestRef {
                forge: Forge::Github,
                host: "github.com".to_owned(),
                project: "cairn/atlas".to_owned(),
                number: 42,
            })
        );
        assert_eq!(
            parse_merge_request_url("https://git.example.org/team/sub/shop/-/merge_requests/7#note_12"),
            Some(MergeRequestRef {
                forge: Forge::Gitlab,
                host: "git.example.org".to_owned(),
                project: "team/sub/shop".to_owned(),
                number: 7,
            })
        );
    }

    #[test]
    fn reads_the_changes_of_both_forges() {
        let github = json!([
            { "filename": "src/a.rs", "additions": 2, "deletions": 1, "patch": "@@ -1 +1,2 @@\n-a\n+b\n+c" },
            { "filename": "logo.png", "previous_filename": "old.png", "additions": 0, "deletions": 0 }
        ]);
        let changes = parse_github_changes(&github).expect("github");
        assert!(changes.is_whole);
        assert_eq!((changes.files[0].added, changes.files[0].removed), (2, 1));
        assert_eq!(changes.files[1].previous_path.as_deref(), Some("old.png"));
        assert_eq!(changes.files[1].patch, None);
        let gitlab = json!([
            { "old_path": "src/a.rs", "new_path": "src/a.rs", "diff": "@@ -1 +1,2 @@\n-a\n+b\n+c\n" },
            { "old_path": "big.json", "new_path": "big.json", "diff": "", "too_large": true }
        ]);
        let changes = parse_gitlab_changes(&gitlab).expect("gitlab");
        assert_eq!((changes.files[0].added, changes.files[0].removed), (2, 1));
        assert_eq!(
            (&changes.files[0].previous_path, &changes.files[1].patch),
            (&None, &None)
        );
        assert!(!Changes::new(vec![changes.files[0].clone(); 100]).is_whole);
    }

    #[test]
    fn merges_the_way_the_repository_allows() {
        let allowed = json!({ "allow_merge_commit": false, "allow_squash_merge": true, "allow_rebase_merge": true });
        assert_eq!(github_merge_method(&allowed), "squash");
        assert_eq!(without_draft_prefix("Draft: feat: export"), "feat: export");
        assert_eq!(without_draft_prefix("feat: Draft"), "feat: Draft");
    }

    #[test]
    fn refuses_what_is_not_a_merge_request() {
        for url in [
            "https://github.com/cairn/atlas",
            "https://github.com/cairn/atlas/issues/3",
            "https://github.com/cairn/atlas/pull/abc",
            "https://gitlab.com/team/shop/-/issues/3",
            "https://gitlab.com/-/merge_requests/3",
            "https://bitbucket.org/team/shop/pull-requests/3",
            "ftp://github.com/cairn/atlas/pull/1",
        ] {
            assert_eq!(parse_merge_request_url(url), None, "{url}");
        }
    }

    #[test]
    fn finds_each_link_of_a_free_text_once() {
        let text = "Main: https://gitlab.com/team/shop/-/merge_requests/7.\n- [api](https://github.com/cairn/api/pull/3), https://gitlab.com/team/shop/-/merge_requests/7 and none";
        assert_eq!(
            merge_request_urls(text),
            [
                "https://gitlab.com/team/shop/-/merge_requests/7",
                "https://github.com/cairn/api/pull/3",
            ]
        );
    }

    #[test]
    fn reads_a_pull_request_its_checks_and_its_open_threads() {
        let answer = json!({ "data": { "repository": { "pullRequest": {
            "title": "feat: relances", "state": "OPEN", "isDraft": false, "headRefOid": "abc",
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "contexts": { "nodes": [
                { "__typename": "CheckRun", "name": "build", "status": "COMPLETED", "conclusion": "SUCCESS", "detailsUrl": "https://ci/1" },
                { "__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "FAILURE", "detailsUrl": "https://ci/2" },
                { "__typename": "StatusContext", "context": "CodeRabbit", "state": "SUCCESS", "targetUrl": null }
            ] } } } }] },
            "reviewThreads": { "nodes": [
                { "id": "T1", "isResolved": false, "path": "src/a.rs", "line": 3,
                  "first": { "nodes": [{ "body": "  Rename this.  ", "url": "https://github.com/c/s/pull/1#r1", "author": { "login": "coderabbitai" } }] },
                  "last": { "nodes": [
                    { "id": "C1", "createdAt": "2026-01-01T09:00:00Z", "author": { "__typename": "Bot" } },
                    { "id": "C2", "createdAt": "2026-01-01T10:00:00Z", "author": { "__typename": "User" } }
                  ] } },
                { "id": "T2", "isResolved": true, "path": null, "line": null,
                  "first": { "nodes": [{ "body": "ok", "url": "u", "author": { "login": "x" } }] },
                  "last": { "nodes": [{ "id": "C3", "createdAt": "2026-01-01T10:00:00Z" }] } }
            ] }
        } } } });
        let reading = parse_github(&answer, &Value::Null).expect("reading");
        assert_eq!(reading.state, MergeRequestState::Open);
        assert_eq!(reading.pipeline, PipelineState::Failed);
        assert_eq!(
            reading.failed_jobs,
            [FailedJob {
                name: "lint".to_owned(),
                url: Some("https://ci/2".to_owned())
            }]
        );
        assert_eq!(
            reading.threads,
            [ForgeThread {
                id: "T1".to_owned(),
                url: "https://github.com/c/s/pull/1#r1".to_owned(),
                author: "coderabbitai".to_owned(),
                excerpt: "Rename this.".to_owned(),
                path: Some("src/a.rs".to_owned()),
                line: Some(3),
                last_note_id: "C2".to_owned(),
                last_note_at: "2026-01-01T10:00:00Z".to_owned(),
                notes: vec![
                    ThreadNote {
                        id: "C1".to_owned(),
                        is_viewer: false,
                        is_bot: true,
                        is_before_push: false,
                    },
                    ThreadNote {
                        id: "C2".to_owned(),
                        is_viewer: false,
                        is_bot: false,
                        is_before_push: false,
                    },
                ],
            }]
        );
    }

    #[test]
    fn waits_for_every_check_before_calling_a_pull_request_failed() {
        let answer = |checks: Value| {
            json!({ "data": { "repository": { "pullRequest": {
                "title": "t", "state": "OPEN", "isDraft": true, "headRefOid": "abc",
                "commits": { "nodes": [{ "commit": { "statusCheckRollup": checks } }] },
                "reviewThreads": { "nodes": [] }
            } } } })
        };
        let running = answer(json!({ "contexts": { "nodes": [
            { "__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "FAILURE" },
            { "__typename": "CheckRun", "name": "build", "status": "IN_PROGRESS", "conclusion": null }
        ] } }));
        let reading = parse_github(&running, &Value::Null).expect("running");
        assert_eq!(
            (reading.state, reading.pipeline),
            (MergeRequestState::Draft, PipelineState::Running)
        );
        assert!(reading.failed_jobs.is_empty());
        assert_eq!(
            parse_github(&answer(Value::Null), &Value::Null).expect("none").pipeline,
            PipelineState::None
        );
    }

    #[test]
    fn reads_a_merge_request_its_pipeline_and_its_open_discussions() {
        let details = json!({
            "title": "feat: relances", "state": "opened", "draft": false, "sha": "abc",
            "web_url": "https://gitlab.com/team/shop/-/merge_requests/7",
            "head_pipeline": { "id": 9, "status": "failed", "sha": "abc" }
        });
        let discussions = json!([
            { "id": "d1", "notes": [
                { "id": 11, "body": "Typo", "author": { "username": "bob" }, "resolvable": true, "resolved": false,
                  "created_at": "2026-01-01T09:00:00Z", "position": { "new_path": "src/a.rs", "new_line": 4 } },
                { "id": 12, "body": "Fixed", "author": { "username": "atlas" }, "resolvable": true, "resolved": false,
                  "created_at": "2026-01-01T10:00:00Z" }
            ] },
            { "id": "d2", "notes": [{ "id": 13, "body": "done", "resolvable": true, "resolved": true }] },
            { "id": "d3", "notes": [{ "id": 14, "body": "changed the title", "system": true, "resolvable": false }] }
        ]);
        let jobs = json!([
            { "name": "test", "web_url": "https://gitlab.com/j/1", "allow_failure": false },
            { "name": "audit", "web_url": "https://gitlab.com/j/2", "allow_failure": true }
        ]);
        let reading = parse_gitlab(&details, &discussions, Some(&jobs), None, &json!([])).expect("reading");
        assert_eq!(reading.pipeline, PipelineState::Failed);
        let jobs: Vec<&str> = reading.failed_jobs.iter().map(|job| job.name.as_str()).collect();
        assert_eq!(jobs, ["test"]);
        assert_eq!(reading.threads.len(), 1);
        let thread = &reading.threads[0];
        assert_eq!(
            (thread.id.as_str(), thread.url.as_str(), thread.last_note_id.as_str()),
            ("d1", "https://gitlab.com/team/shop/-/merge_requests/7#note_11", "12")
        );
        assert_eq!((thread.path.as_deref(), thread.line), (Some("src/a.rs"), Some(4)));
    }

    #[test]
    fn says_nothing_of_the_last_commit_from_the_pipeline_of_an_earlier_one() {
        let details = json!({
            "title": "t", "state": "merged", "sha": "new", "web_url": "u",
            "head_pipeline": { "id": 9, "status": "success", "sha": "old" }
        });
        let reading = parse_gitlab(&details, &json!([]), None, None, &json!([])).expect("reading");
        assert_eq!(
            (reading.state, reading.pipeline),
            (MergeRequestState::Merged, PipelineState::None)
        );
    }

    /// Who writes a comment of a test thread.
    #[derive(Clone, Copy)]
    enum By {
        Viewer,
        Human,
        Bot,
    }

    /// The head commit, made before anything was written in a thread.
    const COMMIT: &str = "2025-12-31T00:00:00Z";
    const PUSH: &str = "2026-01-02T00:00:00Z";
    const BEFORE: &str = "2026-01-01T00:00:00Z";
    const AFTER: &str = "2026-01-03T00:00:00Z";

    /// One thread of the comments `1`, `2`... as each forge shows it, read back by its parser.
    fn read_threads(comments: &[(By, &str)], pushed_at: Option<&str>) -> [(Forge, ForgeThread); 2] {
        let login = |by: By| match by {
            By::Viewer => ("User", "atlas"),
            By::Human => ("User", "bob"),
            By::Bot => ("Bot", "coderabbitai"),
        };
        let nodes: Vec<Value> = (1..)
            .zip(comments)
            .map(|(id, &(by, date))| {
                let (kind, name) = login(by);
                json!({ "id": id.to_string(), "createdAt": date, "viewerDidAuthor": matches!(by, By::Viewer),
                    "author": { "__typename": kind, "login": name } })
            })
            .collect();
        let github = json!({ "data": { "repository": { "pullRequest": {
            "title": "t", "state": "OPEN", "headRefOid": "head",
            "commits": { "nodes": [{ "commit": { "committedDate": COMMIT } }] },
            "reviewThreads": { "nodes": [{ "id": "T1", "isResolved": false,
                "first": { "nodes": [{ "body": "b", "url": "u" }] }, "last": { "nodes": nodes } }] }
        } } } });
        let activity: Vec<Value> = pushed_at
            .iter()
            .flat_map(|date| {
                [
                    json!({ "after": "head", "timestamp": date }),
                    json!({ "after": "earlier", "timestamp": "2025-12-01T00:00:00Z" }),
                ]
            })
            .collect();
        let notes: Vec<Value> = (1..)
            .zip(comments)
            .map(|(id, &(by, date))| {
                json!({ "id": id, "created_at": date, "body": "b", "resolvable": true, "resolved": false,
                    "author": { "username": login(by).1 } })
            })
            .collect();
        let versions: Vec<Value> = pushed_at
            .iter()
            .flat_map(|date| {
                [
                    json!({ "created_at": "2025-12-01T00:00:00Z" }),
                    json!({ "created_at": date }),
                ]
            })
            .collect();
        let gitlab = parse_gitlab(
            &json!({ "title": "t", "state": "opened", "web_url": "u" }),
            &json!([{ "id": "T1", "notes": notes }]),
            None,
            Some("atlas"),
            &json!(versions),
        );
        [
            (
                Forge::Github,
                parse_github(&github, &json!(activity))
                    .expect("github")
                    .threads
                    .remove(0),
            ),
            (Forge::Gitlab, gitlab.expect("gitlab").threads.remove(0)),
        ]
    }

    /// Whether the thread waits for an answer, on both forges, with the agent's answer `answer` if any.
    fn assert_pending(comments: &[(By, &str)], pushed_at: Option<&str>, answer: Option<&str>, is_pending: bool) {
        for (forge, thread) in read_threads(comments, pushed_at) {
            let mut merge_request = MergeRequestRecord {
                threads: vec![thread],
                ..MergeRequestRecord::default()
            };
            if let Some(note_id) = answer {
                let answer = ThreadAnswer {
                    note_id: note_id.to_owned(),
                    answered_at: BEFORE.to_owned(),
                    is_silent: false,
                };
                merge_request.answers.insert("T1".to_owned(), answer);
            }
            let found = merge_request.pending_threads().count() == 1;
            assert_eq!(found, is_pending, "{forge:?}");
        }
    }

    #[test]
    fn skips_a_thread_whose_last_comment_the_forge_account_wrote_in_reply() {
        use By::{Human, Viewer};
        assert_pending(&[(Human, AFTER), (Viewer, AFTER)], Some(PUSH), None, false);
        assert_pending(
            &[(Viewer, AFTER), (Human, AFTER), (Viewer, AFTER)],
            Some(PUSH),
            None,
            false,
        );
        assert_pending(&[(Viewer, AFTER)], Some(PUSH), Some("1"), false);
        assert_pending(&[(Viewer, AFTER), (Viewer, AFTER)], Some(PUSH), Some("1"), false);
        // The master opened it: nothing answered it yet.
        assert_pending(&[(Viewer, AFTER)], Some(PUSH), None, true);
        assert_pending(&[(Viewer, AFTER), (Viewer, AFTER)], Some(PUSH), None, true);
        assert_pending(&[(Viewer, AFTER), (Human, AFTER)], Some(PUSH), None, true);
    }

    #[test]
    fn skips_an_answered_thread_followed_only_by_bot_comments_older_than_the_push() {
        use By::{Bot, Human, Viewer};
        let acknowledged = [(Human, BEFORE), (Viewer, BEFORE), (Bot, BEFORE)];
        assert_pending(&acknowledged, Some(PUSH), None, false);
        assert_pending(&acknowledged, Some(PUSH), Some("2"), false);
        // Answered by the agent through an account the reading does not know as its own.
        assert_pending(
            &[(Bot, BEFORE), (Human, BEFORE), (Bot, BEFORE)],
            Some(PUSH),
            Some("2"),
            false,
        );
        assert_pending(&acknowledged, None, None, true);
        assert_pending(
            &[(Human, BEFORE), (Viewer, BEFORE), (Bot, AFTER)],
            Some(PUSH),
            None,
            true,
        );
        assert_pending(
            &[(Viewer, BEFORE), (Human, BEFORE), (Bot, BEFORE)],
            Some(PUSH),
            None,
            true,
        );
        assert_pending(&[(Bot, BEFORE), (Bot, BEFORE)], Some(PUSH), None, true);
        let followed_up = [(Human, BEFORE), (Viewer, BEFORE), (Human, BEFORE), (Bot, BEFORE)];
        assert_pending(&followed_up, Some(PUSH), None, true);
        assert_pending(&followed_up, Some(PUSH), Some("2"), true);
    }

    #[test]
    fn dates_the_push_rather_than_the_head_commit() {
        use By::{Bot, Human, Viewer};
        // Committed, answered and acknowledged, then pushed.
        let answered = "2026-01-01T10:02:00Z";
        let acknowledged = "2026-01-01T10:03:00Z";
        let thread = [(Human, COMMIT), (Viewer, answered), (Bot, acknowledged)];
        assert_pending(&thread, Some(PUSH), Some("2"), false);
    }

    #[test]
    fn skips_a_comment_settled_without_a_reply_until_someone_writes_after_it() {
        use By::{Bot, Human};
        assert_pending(&[(Human, AFTER)], Some(PUSH), Some("1"), false);
        assert_pending(&[(Human, BEFORE), (Bot, BEFORE)], Some(PUSH), Some("1"), false);
        assert_pending(&[(Human, BEFORE), (Bot, AFTER)], Some(PUSH), Some("1"), true);
        assert_pending(&[(Human, BEFORE), (Human, BEFORE)], Some(PUSH), Some("1"), true);
    }

    #[test]
    fn leaves_the_push_undated_only_when_github_does_not_find_the_activity() {
        let merge_request = parse_merge_request_url("https://github.com/cairn/atlas/pull/1").expect("link");
        let read = |activity| activity_or_undated(&merge_request, activity);
        let missing = "gh failed: gh: Not Found (HTTP 404)".to_owned();
        assert_eq!(read(Err(missing)), Ok(Value::Null));
        for error in [
            "gh failed: gh: Server Error (HTTP 502)",
            "gh failed: gh: API rate limit exceeded (HTTP 403)",
            "gh does not answer",
        ] {
            assert_eq!(read(Err(error.to_owned())), Err(error.to_owned()));
        }
        assert_eq!(read(Ok(json!([]))), Ok(json!([])));
    }

    #[test]
    fn keeps_a_thread_waiting_when_a_date_cannot_be_read() {
        use By::{Bot, Human, Viewer};
        let acknowledged = [(Human, BEFORE), (Viewer, BEFORE), (Bot, "yesterday")];
        assert_pending(&acknowledged, Some(PUSH), None, true);
        let acknowledged = [(Human, BEFORE), (Viewer, BEFORE), (Bot, BEFORE)];
        assert_pending(&acknowledged, Some("yesterday"), None, true);
    }

    #[test]
    fn ignores_the_system_notes_of_gitlab_to_tell_who_spoke_last() {
        let note = |id: u64, username: &str, is_system: bool| {
            json!({ "id": id, "author": { "username": username }, "system": is_system,
                "resolvable": !is_system, "resolved": false })
        };
        let discussions = json!([{ "id": "d1", "notes": [
            note(1, "bob", false), note(2, "atlas", false), note(3, "bob", true)
        ] }]);
        let details = json!({ "title": "t", "state": "opened", "web_url": "u" });
        let is_pending = |viewer| {
            let reading = parse_gitlab(&details, &discussions, None, viewer, &json!([])).expect("reading");
            let merge_request = MergeRequestRecord {
                threads: reading.threads,
                ..MergeRequestRecord::default()
            };
            merge_request.pending_threads().count() == 1
        };
        assert!(!is_pending(Some("atlas")));
        // An account `glab` does not name leaves the thread waiting.
        assert!(is_pending(None));
    }

    #[test]
    fn tells_a_gitlab_bot_by_its_username() {
        for name in [
            "project_12_bot",
            "group_3_bot_a1f",
            "renovate[bot]",
            "danger-bot",
            "ci_bot",
            "coderabbitai",
        ] {
            assert!(is_bot_username(name), "{name}");
        }
        for name in ["bob", "abbot", "project_lead", "robotnik"] {
            assert!(!is_bot_username(name), "{name}");
        }
    }

    #[test]
    fn cuts_a_long_comment_short() {
        let long = "é".repeat(THREAD_EXCERPT_CHARS + 5);
        assert_eq!(excerpt(&long).chars().count(), THREAD_EXCERPT_CHARS + 3);
    }
}
