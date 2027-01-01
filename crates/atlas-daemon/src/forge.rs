// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The forges Atlas works with, GitHub and GitLab: through the account the user connected for the
//! host, else through the `gh` and `glab` tools already set up on the machine.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clock::parse_iso;
use crate::contract::{
    FileChange, Forge, JobView, MergeOptions, MergeRequestState, PipelineState, ReviewThreadView, TriageField,
    TriageView,
};
use crate::language::tr;
use crate::ticket::Stage;
use crate::tools::{first_line, run_tool};

mod accounts;
mod environments;
mod files;
mod github;
mod gitlab;
mod issues;
mod jobs;
mod reviews;
mod triage;
mod verdicts;

pub use accounts::{ForgeAccount, ForgeAccounts, UNAUTHORIZED, accounts_path};
pub use issues::{IssueRef, parse_issue_url};
pub use reviews::Reviews;
pub use verdicts::{ForgeVerdict, LineRemark};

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

/// The host of a link and the parts of its path, without what follows the page.
fn link_segments(url: &str) -> Option<(&str, Vec<&str>)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.split(['#', '?']).next()?;
    let (host, path) = rest.split_once('/')?;
    Some((host, path.split('/').filter(|segment| !segment.is_empty()).collect()))
}

/// The merge request a link points to, none when it is not a merge request of a forge Atlas knows.
/// A fragment or a query after the number (a link to one comment) still names the merge request.
pub fn parse_merge_request_url(url: &str) -> Option<MergeRequestRef> {
    let (host, segments) = link_segments(url)?;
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
    /// Written by the account Atlas is signed in with, which the agent answers through.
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
    pub target_branch: String,
    /// None while the forge is still working it out.
    pub has_conflicts: Option<bool>,
    /// The user merged it himself, in Atlas or on the forge.
    pub is_merged_by_viewer: bool,
    pub reviews: Reviews,
}

/// A file as the branch had it and as the merge request leaves it, none on the side it is not on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileSides {
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

/// The file whose two sides are read; `previous_path` is where it was, for one that moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub previous_path: Option<String>,
}

pub type ForgeFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// What Atlas asks a forge. The tests hand a fake.
pub trait ForgeClient: Send + Sync {
    fn read(&self, merge_request: MergeRequestRef) -> ForgeFuture<ForgeReading>;
    /// Posts `body` as an answer in the thread; returns the id of the new comment.
    fn reply(&self, merge_request: MergeRequestRef, thread_id: String, body: String) -> ForgeFuture<String>;
    /// The threads still open, whole.
    fn threads(&self, merge_request: MergeRequestRef) -> ForgeFuture<Vec<ReviewThreadView>>;
    fn resolve_thread(&self, merge_request: MergeRequestRef, thread_id: String) -> ForgeFuture<()>;
    fn changes(&self, merge_request: MergeRequestRef) -> ForgeFuture<Changes>;
    /// Merges at `head_sha`, and only there: the forge refuses if something was pushed since. A
    /// draft is marked ready first.
    fn merge(
        &self,
        merge_request: MergeRequestRef,
        head_sha: String,
        is_draft: bool,
        options: MergeOptions,
    ) -> ForgeFuture<()>;
    /// Approves the commit `head_sha` in the name of the user, or takes his approval back.
    fn approve(&self, merge_request: MergeRequestRef, head_sha: String, is_approved: bool) -> ForgeFuture<()>;
    /// Posts what the user says of the commit `head_sha`, as one review.
    fn post_verdict(&self, merge_request: MergeRequestRef, head_sha: String, verdict: ForgeVerdict) -> ForgeFuture<()>;
    /// The open issues of a project assigned to the user.
    fn issues(&self, project: ForgeProject) -> ForgeFuture<Vec<ForgeIssue>>;
    /// The open merge requests of a project, drafts apart, assigned to the user, that wait for
    /// his review or that he opened.
    fn assigned(&self, project: ForgeProject) -> ForgeFuture<Vec<AssignedMergeRequest>>;
    /// Moves an issue to a stage, never backwards; returns the name of its new status, none when it
    /// stays where it is. `last` is the status Atlas gave it before.
    fn advance_issue(&self, issue: IssueRef, stage: Stage, last: Option<String>) -> ForgeFuture<Option<String>>;
    /// The page of the environment deployed for a commit of a merge request, none without one.
    fn environment(&self, merge_request: MergeRequestRef, head_sha: String) -> ForgeFuture<Option<String>>;
    /// The jobs of the pipeline of a commit, in the order they run.
    fn jobs(&self, merge_request: MergeRequestRef, head_sha: String) -> ForgeFuture<Vec<JobView>>;
    /// The text of a file at a commit of a merge request.
    fn file(&self, merge_request: MergeRequestRef, sha: String, path: String) -> ForgeFuture<String>;
    /// Both sides of a file, whatever it holds.
    fn sides(&self, merge_request: MergeRequestRef, sha: String, file: ChangedFile) -> ForgeFuture<FileSides>;
    /// Who a merge request is given to, its labels and its target, with those it could get.
    fn triage(&self, merge_request: MergeRequestRef) -> ForgeFuture<TriageView>;
    /// Gives a field of a merge request these names, and only them.
    fn set_triage(&self, merge_request: MergeRequestRef, field: TriageField, names: Vec<String>) -> ForgeFuture<()>;
}

/// A merge request that concerns the user: given to him, or his own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignedMergeRequest {
    /// `shop#7` on GitHub, `shop!7` on GitLab.
    pub reference: String,
    /// Where it comes from, as the user reads it.
    pub label: String,
    pub url: String,
    pub author: String,
    pub head_sha: String,
    pub updated_at: String,
    /// His review is waited for.
    pub is_reviewer: bool,
    pub is_assignee: bool,
    /// He opened it.
    pub is_author: bool,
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
    /// Where it comes from, as the user reads it.
    pub label: String,
}

/// The host and the path of a git remote, none for a folder of the machine.
fn split_remote(url: &str) -> Option<(&str, &str)> {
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
    (!host.is_empty() && path.contains('/')).then_some((host, path))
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

/// Those of the open merge requests that name `viewer` as author, assignee or reviewer. A review
/// asked of a whole team names nobody.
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
    let names_viewer = |merge_request: &Value, role: &str| {
        let people = merge_request[role].as_array();
        people.is_some_and(|people| people.iter().any(|person| person[login] == viewer))
    };
    let is_author = |merge_request: &Value| merge_request[author][login] == viewer;
    let is_for_viewer = |merge_request: &&Value| {
        let is_given = names_viewer(merge_request, "assignees") || names_viewer(merge_request, reviewers);
        merge_request["draft"] != true && (is_given || is_author(merge_request))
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
                is_reviewer: names_viewer(merge_request, reviewers),
                is_assignee: names_viewer(merge_request, "assignees"),
                is_author: is_author(merge_request),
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

/// How the API of a host is reached.
enum Access {
    Account(ForgeAccount),
    /// The tool of the forge, run with this environment.
    Tool(&'static str, Vec<(String, String)>),
}

/// The API of one host.
struct Api {
    access: Access,
    host: String,
}

impl Api {
    async fn get(&self, path: &str) -> Result<Value, String> {
        self.call("GET", path, None).await
    }

    /// Asks the API, or says why it could not be, the HTTP status of its answer included.
    async fn call(&self, method: &'static str, path: &str, body: Option<Value>) -> Result<Value, String> {
        match &self.access {
            Access::Account(account) => {
                let (account, path) = (account.clone(), path.to_owned());
                let answer = tokio::task::spawn_blocking(move || account.call(method, &path, body.as_ref())).await;
                answer.map_err(|error| error.to_string())?
            }
            Access::Tool(program, environment) => {
                let mut args = vec!["api", "--hostname", &self.host, "-X", method, path];
                if body.is_some() {
                    // On stdin, so no free text goes through a command line.
                    args.extend(["--input", "-", "-H", "Content-Type: application/json"]);
                }
                let stdin = body.map(|body| body.to_string());
                let output = run_tool(environment, program, &args, stdin, CLI_TIMEOUT).await?;
                if !output.status.success() {
                    return Err(self.failed(&first_line(&output)));
                }
                if output.stdout.is_empty() {
                    return Ok(Value::Null);
                }
                serde_json::from_slice(&output.stdout).map_err(|_| self.unexpected_answer())
            }
        }
    }

    async fn graphql(&self, query: &str, variables: Value) -> Result<Value, String> {
        let request = json!({ "query": query, "variables": variables });
        let answer = self.call("POST", "graphql", Some(request)).await?;
        match text_at(&answer, "/errors/0/message") {
            Some(message) => Err(self.failed(&message)),
            None => Ok(answer),
        }
    }

    /// Who answers: the host, or the tool that asks it.
    fn name(&self) -> &str {
        match &self.access {
            Access::Account(_) => &self.host,
            Access::Tool(program, _) => program,
        }
    }

    fn failed(&self, detail: &str) -> String {
        let name = self.name();
        tr!("{name} a échoué : {detail}", "{name} failed: {detail}")
    }

    fn unexpected_answer(&self) -> String {
        let name = self.name();
        tr!("réponse inattendue de {name}", "unexpected answer from {name}")
    }
}

/// The forges of the outside.
pub struct RealForge {
    /// Where the accounts the user connected are kept, read at each call: a new one holds at once.
    pub home: PathBuf,
    /// The one the agents get, which the tools of the machine run with.
    pub environment: Vec<(String, String)>,
}

impl RealForge {
    fn api(&self, forge: Forge, host: &str) -> Result<Api, String> {
        let accounts = ForgeAccounts::read(&self.home).map_err(|error| error.to_string())?;
        Ok(match accounts.of(host) {
            Some(account) => Api {
                host: account.host().to_owned(),
                access: Access::Account(account.clone()),
            },
            None => {
                let program = match forge {
                    Forge::Github => "gh",
                    Forge::Gitlab => "glab",
                };
                Api {
                    host: host.to_owned(),
                    access: Access::Tool(program, self.environment.clone()),
                }
            }
        })
    }
}

impl ForgeClient for RealForge {
    fn read(&self, merge_request: MergeRequestRef) -> ForgeFuture<ForgeReading> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move {
            let api = api?;
            match merge_request.forge {
                Forge::Github => github::read(&api, &merge_request).await,
                Forge::Gitlab => gitlab::read(&api, &merge_request).await,
            }
        })
    }

    fn reply(&self, merge_request: MergeRequestRef, thread_id: String, body: String) -> ForgeFuture<String> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move {
            let api = api?;
            match merge_request.forge {
                Forge::Github => github::reply(&api, &thread_id, &body).await,
                Forge::Gitlab => gitlab::reply(&api, &merge_request, &thread_id, &body).await,
            }
        })
    }

    fn threads(&self, merge_request: MergeRequestRef) -> ForgeFuture<Vec<ReviewThreadView>> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move { reviews::threads(&api?, &merge_request).await })
    }

    fn resolve_thread(&self, merge_request: MergeRequestRef, thread_id: String) -> ForgeFuture<()> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move { reviews::resolve(&api?, &merge_request, &thread_id).await })
    }

    fn changes(&self, merge_request: MergeRequestRef) -> ForgeFuture<Changes> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move {
            let api = api?;
            match merge_request.forge {
                Forge::Github => github::changes(&api, &merge_request).await,
                Forge::Gitlab => gitlab::changes(&api, &merge_request).await,
            }
        })
    }

    fn merge(
        &self,
        merge_request: MergeRequestRef,
        head_sha: String,
        is_draft: bool,
        options: MergeOptions,
    ) -> ForgeFuture<()> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move {
            let api = api?;
            match merge_request.forge {
                Forge::Github => github::merge(&api, &merge_request, &head_sha, is_draft, options).await,
                Forge::Gitlab => gitlab::merge(&api, &merge_request, &head_sha, is_draft, options).await,
            }
        })
    }

    fn approve(&self, merge_request: MergeRequestRef, head_sha: String, is_approved: bool) -> ForgeFuture<()> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move {
            let api = api?;
            match merge_request.forge {
                Forge::Github => github::approve(&api, &merge_request, &head_sha, is_approved).await,
                Forge::Gitlab => gitlab::approve(&api, &merge_request, &head_sha, is_approved).await,
            }
        })
    }

    fn post_verdict(&self, merge_request: MergeRequestRef, head_sha: String, verdict: ForgeVerdict) -> ForgeFuture<()> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move {
            let api = api?;
            match merge_request.forge {
                Forge::Github => verdicts::post_on_github(&api, &merge_request, &head_sha, &verdict).await,
                Forge::Gitlab => verdicts::post_on_gitlab(&api, &merge_request, &head_sha, &verdict).await,
            }
        })
    }

    fn issues(&self, project: ForgeProject) -> ForgeFuture<Vec<ForgeIssue>> {
        let api = self.api(project.forge, &project.host);
        Box::pin(async move {
            let api = api?;
            let path = match project.forge {
                Forge::Github => format!(
                    "search/issues?q=repo:{}+is:issue+is:open+assignee:@me&per_page={PAGE_SIZE}",
                    project.path
                ),
                Forge::Gitlab => format!(
                    "{}/issues?state=opened&scope=assigned_to_me&per_page={PAGE_SIZE}",
                    gitlab::project_path(&project.path)
                ),
            };
            parse_issues(&api.get(&path).await?, &project).ok_or_else(|| api.unexpected_answer())
        })
    }

    fn assigned(&self, project: ForgeProject) -> ForgeFuture<Vec<AssignedMergeRequest>> {
        let api = self.api(project.forge, &project.host);
        Box::pin(async move {
            let api = api?;
            // The list says who each merge request is for: one call for a project, where the search
            // of GitHub takes one per role and refuses more than a few of them a minute.
            let path = match project.forge {
                Forge::Github => format!(
                    "repos/{}/pulls?state=open&sort=updated&direction=desc&per_page={PAGE_SIZE}",
                    project.path
                ),
                Forge::Gitlab => format!(
                    "{}/merge_requests?state=opened&order_by=updated_at&sort=desc&per_page={PAGE_SIZE}",
                    gitlab::project_path(&project.path)
                ),
            };
            let viewer = text_at(&api.get("user").await?, project.forge.login_pointer());
            let viewer = viewer.ok_or_else(|| api.unexpected_answer())?;
            parse_assigned(&api.get(&path).await?, &viewer, &project).ok_or_else(|| api.unexpected_answer())
        })
    }

    fn advance_issue(&self, issue: IssueRef, stage: Stage, last: Option<String>) -> ForgeFuture<Option<String>> {
        let api = self.api(issue.project.forge, &issue.project.host);
        Box::pin(async move { issues::advance(&api?, &issue, stage, last.as_deref()).await })
    }

    fn environment(&self, merge_request: MergeRequestRef, head_sha: String) -> ForgeFuture<Option<String>> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move { environments::deployed(&api?, &merge_request, &head_sha).await })
    }

    fn jobs(&self, merge_request: MergeRequestRef, head_sha: String) -> ForgeFuture<Vec<JobView>> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move { jobs::read(&api?, &merge_request, &head_sha).await })
    }

    fn file(&self, merge_request: MergeRequestRef, sha: String, path: String) -> ForgeFuture<String> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move { files::read(&api?, &merge_request, &sha, &path).await })
    }

    fn sides(&self, merge_request: MergeRequestRef, sha: String, file: ChangedFile) -> ForgeFuture<FileSides> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move { files::sides(&api?, &merge_request, &sha, &file).await })
    }

    fn triage(&self, merge_request: MergeRequestRef) -> ForgeFuture<TriageView> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move { triage::read(&api?, &merge_request).await })
    }

    fn set_triage(&self, merge_request: MergeRequestRef, field: TriageField, names: Vec<String>) -> ForgeFuture<()> {
        let api = self.api(merge_request.forge, &merge_request.host);
        Box::pin(async move { triage::set(&api?, &merge_request, field, &names).await })
    }
}

impl Forge {
    /// Where the API names the account in what it says of a user.
    fn login_pointer(self) -> &'static str {
        match self {
            Self::Github => "/login",
            Self::Gitlab => "/username",
        }
    }
}

fn text_at(value: &Value, pointer: &str) -> Option<String> {
    value.pointer(pointer)?.as_str().map(str::to_owned)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{FileStatus, ForgeAccountInput, Verdict};
    use crate::store::{MergeRequestRecord, ThreadAnswer};
    use crate::testing::FakeServer;

    fn parse_remote(url: &str) -> Option<ForgeProject> {
        ForgeAccounts::default().project_of(url)
    }

    /// A forge at `server`, connected with a token.
    pub(super) fn connected(server: &FakeServer, home: &std::path::Path) -> RealForge {
        let input = ForgeAccountInput {
            address: server.address.clone(),
            token: "secret".to_owned(),
        };
        let account = ForgeAccount::open(&input).expect("account");
        ForgeAccounts::default().keep(account, home).expect("save");
        RealForge {
            home: home.to_owned(),
            // No tool would be found: nothing falls back on one.
            environment: Vec::new(),
        }
    }

    #[tokio::test]
    async fn merges_through_the_account_connected_for_the_host() {
        let server = FakeServer::start(|request| match request.path.as_str() {
            "/api/v4/user" => (200, json!({ "username": "jane" })),
            path if path.ends_with("/merge") => (409, json!({ "message": "SHA does not match HEAD" })),
            _ => (200, json!({ "title": "Draft: feat: export" })),
        });
        let home = tempfile::tempdir().expect("home");
        let forge = connected(&server, home.path());
        let url = format!("{}/team/shop/-/merge_requests/7", server.address);
        let merge_request = parse_merge_request_url(&url).expect("link");
        let options = MergeOptions {
            deletes_branch: true,
            squashes: false,
        };
        let merged = forge.merge(merge_request, "abc".to_owned(), true, options).await;
        assert!(merged.unwrap_err().ends_with("SHA does not match HEAD (HTTP 409)"));
        let asked: Vec<_> = server
            .requests()
            .into_iter()
            .skip(1)
            .map(|request| (request.method, request.path, request.body))
            .collect();
        let path = "/api/v4/projects/team%2Fshop/merge_requests/7";
        let of = |method: &str, path: String, body| (method.to_owned(), path, body);
        assert_eq!(
            asked,
            [
                of("GET", path.to_owned(), Value::Null),
                of("PUT", path.to_owned(), json!({ "title": "feat: export" })),
                of(
                    "PUT",
                    format!("{path}/merge"),
                    json!({ "sha": "abc", "squash": false, "should_remove_source_branch": true }),
                ),
            ]
        );
    }

    /// What a forge was asked to change once `forge.approve` went through `link`, and what it said.
    async fn approve_at(server: &FakeServer, link: &str, is_approved: bool) -> (Result<(), String>, Vec<Value>) {
        let home = tempfile::tempdir().expect("home");
        let forge = connected(server, home.path());
        let merge_request = parse_merge_request_url(&format!("{}{link}", server.address)).expect("link");
        let outcome = forge.approve(merge_request, "abc".to_owned(), is_approved).await;
        let changes = server.requests().into_iter().filter(|request| request.method != "GET");
        let changes = changes.map(|request| json!([request.method, request.path, request.body]));
        (outcome, changes.collect())
    }

    #[tokio::test]
    async fn approves_on_gitlab_unless_the_account_already_did_or_may_not() {
        let gitlab = |has_approved: bool, can_approve: bool| {
            FakeServer::start(move |request| match request.path.as_str() {
                "/api/v4/user" => (200, json!({ "username": "jane" })),
                path if path.ends_with("/approvals") => (
                    200,
                    json!({ "user_has_approved": has_approved, "user_can_approve": can_approve }),
                ),
                _ => (201, json!({})),
            })
        };
        let link = "/team/shop/-/merge_requests/7";
        let path = "/api/v4/projects/team%2Fshop/merge_requests/7";
        let (outcome, asked) = approve_at(&gitlab(false, true), link, true).await;
        outcome.expect("approved");
        assert_eq!(asked, [json!(["POST", format!("{path}/approve"), { "sha": "abc" }])]);
        let (outcome, asked) = approve_at(&gitlab(true, false), link, true).await;
        assert_eq!((outcome, asked.len()), (Ok(()), 0));
        let (outcome, asked) = approve_at(&gitlab(false, false), link, true).await;
        assert!(outcome.unwrap_err().contains("ne peut pas approuver") && asked.is_empty());
        let (outcome, asked) = approve_at(&gitlab(true, false), link, false).await;
        outcome.expect("taken back");
        assert_eq!(asked, [json!(["POST", format!("{path}/unapprove"), {}])]);
    }

    #[tokio::test]
    async fn approves_on_github_what_others_wrote_and_dismisses_only_its_own_reviews() {
        let github = |author: &'static str| {
            FakeServer::start(move |request| match request.path.as_str() {
                "/api/v3/user" => (200, json!({ "login": "jane" })),
                "/api/v3/repos/team/shop/pulls/7" => (200, json!({ "user": { "login": author } })),
                path if path.contains("/reviews?") => (
                    200,
                    json!([
                        { "id": 1, "state": "APPROVED", "user": { "login": "sam" } },
                        { "id": 2, "state": "COMMENTED", "user": { "login": "jane" } },
                        { "id": 3, "state": "APPROVED", "user": { "login": "jane" } }
                    ]),
                ),
                path if path.starts_with("/api/v4") => (404, json!({ "message": "Not Found" })),
                _ => (200, json!({})),
            })
        };
        let (link, path) = ("/team/shop/pull/7", "/api/v3/repos/team/shop/pulls/7/reviews");
        let (outcome, asked) = approve_at(&github("sam"), link, true).await;
        outcome.expect("approved");
        assert_eq!(
            asked,
            [json!(["POST", path, { "commit_id": "abc", "event": "APPROVE" }])]
        );
        let (outcome, asked) = approve_at(&github("jane"), link, true).await;
        assert!(outcome.unwrap_err().contains("sa propre PR") && asked.is_empty());
        let (outcome, asked) = approve_at(&github("sam"), link, false).await;
        outcome.expect("taken back");
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0][1], format!("{path}/3/dismissals"));
    }

    async fn say_at(server: &FakeServer, link: &str) -> (Result<(), String>, Vec<Value>) {
        let home = tempfile::tempdir().expect("home");
        let forge = connected(server, home.path());
        let merge_request = parse_merge_request_url(&format!("{}{link}", server.address)).expect("link");
        let verdict = ForgeVerdict {
            verdict: Verdict::RequestChanges,
            text: "Deux points.".to_owned(),
            remarks: vec![LineRemark {
                path: "src/a.rs".to_owned(),
                previous_path: Some("src/old.rs".to_owned()),
                line: 4,
                text: "Lent.".to_owned(),
            }],
        };
        let outcome = forge.post_verdict(merge_request, "abc".to_owned(), verdict).await;
        let changes = server.requests().into_iter().filter(|request| request.method != "GET");
        let changes = changes.map(|request| json!([request.method, request.path, request.body]));
        (outcome, changes.collect())
    }

    #[tokio::test]
    async fn posts_a_verdict_as_one_review_on_github() {
        let server = FakeServer::start(|request| match request.path.as_str() {
            "/api/v3/user" => (200, json!({ "login": "jane" })),
            path if path.starts_with("/api/v4") => (404, json!({ "message": "Not Found" })),
            _ => (200, json!({})),
        });
        let (outcome, asked) = say_at(&server, "/team/shop/pull/7").await;
        outcome.expect("posted");
        let remark = json!({ "path": "src/a.rs", "line": 4, "side": "RIGHT", "body": "Lent." });
        let review = json!({ "commit_id": "abc", "event": "REQUEST_CHANGES", "body": "Deux points.",
            "comments": [remark] });
        assert_eq!(
            asked,
            [json!(["POST", "/api/v3/repos/team/shop/pulls/7/reviews", review])]
        );
    }

    #[tokio::test]
    async fn publishes_only_its_own_drafts_on_gitlab_and_takes_them_back_when_one_is_refused() {
        let gitlab = |head: &'static str, is_position_refused: bool| {
            FakeServer::start(move |request| {
                let refs = json!({ "diff_refs": { "base_sha": "b", "start_sha": "s", "head_sha": head } });
                match (request.method.as_str(), request.path.as_str()) {
                    ("GET", path) if path.ends_with("/merge_requests/7") => (200, refs),
                    ("POST", path) if path.ends_with("/draft_notes") => {
                        let is_on_line = !request.body["position"].is_null();
                        if is_on_line && is_position_refused {
                            (400, json!({ "message": "invalid position" }))
                        } else {
                            (201, json!({ "id": if is_on_line { 12 } else { 11 } }))
                        }
                    }
                    ("GET", _) => (200, json!({ "username": "jane" })),
                    _ => (200, json!({})),
                }
            })
        };
        let link = "/team/shop/-/merge_requests/7";
        let drafts = "/api/v4/projects/team%2Fshop/merge_requests/7/draft_notes";
        let (outcome, asked) = say_at(&gitlab("abc", false), link).await;
        outcome.expect("posted");
        assert_eq!(asked.len(), 3);
        assert_eq!(asked[1][2]["position"]["old_path"], "src/old.rs");
        assert_eq!(
            asked[2],
            json!(["POST", format!("{drafts}/bulk_publish"),
                { "ids": [11, 12], "reviewer_state": "requested_changes" }])
        );

        let (outcome, asked) = say_at(&gitlab("abc", true), link).await;
        assert!(outcome.is_err());
        let last = asked.last().expect("a request");
        assert_eq!((&last[0], &last[1]), (&json!("DELETE"), &json!(format!("{drafts}/11"))));

        let (outcome, asked) = say_at(&gitlab("def", false), link).await;
        assert!(outcome.unwrap_err().contains("vient de changer") && asked.is_empty());
    }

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
                    .map(|found| (found.reference, found.author, found.head_sha, found.is_reviewer));
                names.collect::<Vec<_>>()
            })
        };
        let kept = |reference: &str, is_reviewer: bool| {
            (reference.to_owned(), "john".to_owned(), "abc".to_owned(), is_reviewer)
        };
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
        assert_eq!(
            read(github, &answer),
            Some(vec![kept("shop#1", false), kept("shop#2", true)])
        );
        let answer = json!([{ "iid": 7, "web_url": "https://gitlab.com/team/shop/-/merge_requests/7",
            "author": { "username": "john" }, "sha": "abc", "draft": false, "updated_at": "2026-01-01T10:00:00Z",
            "assignees": [], "reviewers": [{ "username": "jane" }] }]);
        assert_eq!(
            read("git@gitlab.com:team/shop.git", &answer),
            Some(vec![kept("shop!7", true)])
        );
        assert_eq!(read(github, &json!({ "message": "Not Found" })), None);
    }

    #[test]
    fn keeps_the_merge_requests_the_viewer_opened() {
        let project = parse_remote("git@github.com:team/shop.git").expect("project");
        let pull = |number: u64, is_draft: bool| {
            json!({ "number": number, "html_url": format!("https://github.com/team/shop/pull/{number}"),
                "user": { "login": "jane" }, "head": { "sha": "abc" }, "draft": is_draft,
                "updated_at": "2026-01-01T10:00:00Z", "assignees": [], "requested_reviewers": [] })
        };
        let found = parse_assigned(&json!([pull(1, false), pull(2, true)]), "jane", &project).expect("merge requests");
        let roles = |found: &AssignedMergeRequest| (found.is_author, found.is_assignee, found.is_reviewer);
        assert_eq!(found.iter().map(roles).collect::<Vec<_>>(), [(true, false, false)]);
        assert_eq!(parse_assigned(&json!([pull(1, false)]), "john", &project), Some(vec![]));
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
            { "filename": "logo.png", "previous_filename": "old.png", "additions": 0, "deletions": 0,
              "status": "renamed" },
            { "filename": "new.rs", "status": "added" },
            { "filename": "gone.rs", "status": "removed" }
        ]);
        let statuses = |changes: &Changes| changes.files.iter().map(|file| file.status).collect::<Vec<_>>();
        let changes = github::parse_changes(&github).expect("github");
        assert!(changes.is_whole);
        assert_eq!((changes.files[0].added, changes.files[0].removed), (2, 1));
        assert_eq!(changes.files[1].previous_path.as_deref(), Some("old.png"));
        assert_eq!(changes.files[1].patch, None);
        let [added, removed, changed] = [FileStatus::Added, FileStatus::Removed, FileStatus::Changed];
        assert_eq!(statuses(&changes), [changed, changed, added, removed]);
        let gitlab = json!([
            { "old_path": "src/a.rs", "new_path": "src/a.rs", "diff": "@@ -1 +1,2 @@\n-a\n+b\n+c\n" },
            { "old_path": "big.json", "new_path": "big.json", "diff": "", "too_large": true },
            { "old_path": "new.rs", "new_path": "new.rs", "diff": "", "new_file": true, "deleted_file": false },
            { "old_path": "gone.rs", "new_path": "gone.rs", "diff": "", "new_file": false, "deleted_file": true }
        ]);
        let changes = gitlab::parse_changes(&gitlab).expect("gitlab");
        assert_eq!(statuses(&changes), [changed, changed, added, removed]);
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
        assert_eq!(github::merge_method(&allowed, false), Some("rebase"));
        assert_eq!(github::merge_method(&allowed, true), Some("squash"));
        let no_squash = json!({ "allow_merge_commit": true, "allow_squash_merge": false });
        assert_eq!(github::merge_method(&no_squash, true), None);
        let only_squash = json!({ "allow_merge_commit": false, "allow_squash_merge": true });
        assert_eq!(github::merge_method(&only_squash, false), Some("squash"));
        assert_eq!(gitlab::without_draft_prefix("Draft: feat: export"), "feat: export");
        assert_eq!(gitlab::without_draft_prefix("feat: Draft"), "feat: Draft");
    }

    #[test]
    fn never_deletes_the_branch_of_a_fork() {
        let pull = |head: &str| {
            json!({
                "head": { "ref": "feat/export csv", "repo": { "full_name": head } },
                "base": { "repo": { "full_name": "team/shop" } },
            })
        };
        assert_eq!(
            github::branch_to_delete(&pull("team/shop")).as_deref(),
            Some("repos/team/shop/git/refs/heads/feat/export%20csv")
        );
        assert_eq!(github::branch_to_delete(&pull("someone/shop")), None);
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
        let reading = github::parse(&answer, &Value::Null).expect("reading");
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
        let reading = github::parse(&running, &Value::Null).expect("running");
        assert_eq!(
            (reading.state, reading.pipeline),
            (MergeRequestState::Draft, PipelineState::Running)
        );
        assert!(reading.failed_jobs.is_empty());
        assert_eq!(
            github::parse(&answer(Value::Null), &Value::Null)
                .expect("none")
                .pipeline,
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
        let reading = gitlab::parse(&details, &discussions, Some(&jobs), None, &json!([])).expect("reading");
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
        let reading = gitlab::parse(&details, &json!([]), None, None, &json!([])).expect("reading");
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
        let gitlab = gitlab::parse(
            &json!({ "title": "t", "state": "opened", "web_url": "u" }),
            &json!([{ "id": "T1", "notes": notes }]),
            None,
            Some("atlas"),
            &json!(versions),
        );
        [
            (
                Forge::Github,
                github::parse(&github, &json!(activity))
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
        // The user opened it: nothing answered it yet.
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
        let read = |activity| github::activity_or_undated(&merge_request, activity);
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
            let reading = gitlab::parse(&details, &discussions, None, viewer, &json!([])).expect("reading");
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
            assert!(gitlab::is_bot_username(name), "{name}");
        }
        for name in ["bob", "abbot", "project_lead", "robotnik"] {
            assert!(!gitlab::is_bot_username(name), "{name}");
        }
    }

    #[test]
    fn cuts_a_long_comment_short() {
        let long = "é".repeat(THREAD_EXCERPT_CHARS + 5);
        assert_eq!(excerpt(&long).chars().count(), THREAD_EXCERPT_CHARS + 3);
    }
}
