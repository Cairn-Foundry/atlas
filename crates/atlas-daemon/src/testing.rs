// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A whole factory for tests: a real git repository and registry, with fake terminals in place of
//! Claude Code sessions.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use foundry_pty::{PtyEvent, PtySize};
use tokio::sync::mpsc;

use crate::catalogue::{Catalogue, LiveCatalogue};
use crate::clock::tests::TestClock;
use crate::config::{AtlasConfig, parse_config};
use crate::contract::{
    ApproverView, ChatMessage, CreateAgentInput, FileChange, FileStatus, JobView, MergeOptions, MergeRequestState,
    PipelineState, PlanDecision, PlanDecisionInput, PlannedStep, ReviewThreadView, StepState, TriageField, TriageView,
};
use crate::contract::{MessageCard, MessageKind};
use crate::forge::{
    AssignedMergeRequest, ChangedFile, Changes, FileSides, ForgeClient, ForgeFuture, ForgeIssue, ForgeProject,
    ForgeReading, ForgeThread, ForgeVerdict, IssueRef, MergeRequestRef, Reviews, parse_merge_request_url,
};
use crate::mcp::{Hands, McpServer};
use crate::notifier::Notifier;
use crate::orchestrator::{ClaudeResult, ClaudeRunner, Orchestrator, ThreadId};
use crate::service::{AgentService, CompleteStepInput, FieldValue, ServiceDeps, Wakeup};
use crate::store::{AgentRecord, Store, to_agent_view};
use crate::terminal::{SpawnRequest, TerminalLauncher, TerminalProcess, TerminalSink};
use crate::ticket::Stage;

pub(crate) const TOKEN: &str = "secret";
pub(crate) const DAEMON_URL: &str = "http://127.0.0.1:4317";
pub(crate) const HOOK_EXECUTABLE: &str = "/opt/atlas/atlas-daemon";
/// The merge request the agents of the tests open.
pub(crate) const MR: &str = "https://gitlab.com/team/shop/-/merge_requests/7";
pub(crate) const DAY_MINUTES: i64 = 24 * 60;
const CONFIG: &str = "agentArgs: [\"--effort\", \"high\"]\napprovalTimeoutSeconds: 1\n\
defaultSteps: [qualification, plan, implementation, tests, review, correction, ship]\n";
/// Long enough for the timers a closed step arms (the session switch) to run.
const TIMER_SLACK: Duration = Duration::from_millis(250);

/// A session started by the service, as a test sees and drives it.
pub(crate) struct FakeSession {
    pub(crate) request: SpawnRequest,
    sink: TerminalSink,
    written: Mutex<String>,
    is_killed: AtomicBool,
}

impl FakeSession {
    /// Value following `flag` in the spawn arguments.
    pub(crate) fn arg(&self, flag: &str) -> Option<&str> {
        let index = self.request.args.iter().position(|argument| argument == flag)?;
        self.request.args.get(index + 1).map(String::as_str)
    }

    /// The prompt the session was started with: its last argument.
    pub(crate) fn prompt(&self) -> &str {
        self.request.args.last().map_or("", String::as_str)
    }

    pub(crate) fn env(&self, name: &str) -> Option<&str> {
        self.request
            .env
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub(crate) fn written(&self) -> String {
        self.written.lock().expect("written").clone()
    }

    pub(crate) fn is_killed(&self) -> bool {
        self.is_killed.load(Ordering::SeqCst)
    }

    pub(crate) fn print(&self, data: &str) {
        self.print_bytes(data.as_bytes());
    }

    pub(crate) fn print_bytes(&self, data: &[u8]) {
        (self.sink)(PtyEvent::Data(data.to_vec()));
    }

    /// The process ends by itself.
    pub(crate) fn exit(&self, code: Option<i32>) {
        (self.sink)(PtyEvent::Exit(code));
    }
}

struct FakeProcess(Arc<FakeSession>);

impl TerminalProcess for FakeProcess {
    fn write(&self, data: &[u8]) {
        self.0
            .written
            .lock()
            .expect("written")
            .push_str(&String::from_utf8_lossy(data));
    }

    fn resize(&self, _size: PtySize) {}

    fn kill(&self) {
        if !self.0.is_killed.swap(true, Ordering::SeqCst) {
            self.0.exit(Some(0));
        }
    }
}

#[derive(Default)]
pub(crate) struct FakeTerminals {
    sessions: Mutex<Vec<Arc<FakeSession>>>,
    /// When set, the next spawn fails with this reason.
    pub(crate) failure: Mutex<Option<String>>,
}

impl FakeTerminals {
    pub(crate) fn count(&self) -> usize {
        self.sessions.lock().expect("sessions").len()
    }

    pub(crate) fn last(&self) -> Arc<FakeSession> {
        Arc::clone(
            self.sessions
                .lock()
                .expect("sessions")
                .last()
                .expect("a session was started"),
        )
    }
}

struct FakeLauncher(Arc<FakeTerminals>);

impl TerminalLauncher for FakeLauncher {
    fn spawn(&self, request: &SpawnRequest, sink: TerminalSink) -> Result<Box<dyn TerminalProcess>, String> {
        if let Some(reason) = self.0.failure.lock().expect("failure").take() {
            return Err(reason);
        }
        let session = Arc::new(FakeSession {
            request: request.clone(),
            sink,
            written: Mutex::new(String::new()),
            is_killed: AtomicBool::new(false),
        });
        self.0.sessions.lock().expect("sessions").push(Arc::clone(&session));
        Ok(Box::new(FakeProcess(session)))
    }
}

#[derive(Clone, Default)]
pub(crate) struct RecordingNotifier(Arc<Mutex<Vec<String>>>);

impl RecordingNotifier {
    /// Body of each notification shown.
    pub(crate) fn sent(&self) -> Vec<String> {
        self.0.lock().expect("notifications").clone()
    }
}

impl Notifier for RecordingNotifier {
    fn notify(&self, _title: &str, body: &str) {
        self.0.lock().expect("notifications").push(body.to_owned());
    }
}

#[derive(Debug, Clone)]
pub(crate) struct HttpRequest {
    pub(crate) method: String,
    /// The query included.
    pub(crate) path: String,
    pub(crate) authorization: String,
    /// Null without one.
    pub(crate) body: serde_json::Value,
}

/// A server on this machine that answers JSON over HTTP and keeps what it was asked.
pub(crate) struct FakeServer {
    pub(crate) address: String,
    requests: Arc<Mutex<Vec<HttpRequest>>>,
}

impl FakeServer {
    pub(crate) fn start(answer: impl Fn(&HttpRequest) -> (u16, serde_json::Value) + Send + 'static) -> Self {
        use std::io::{BufRead, BufReader, Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
        let server = Self {
            address: format!("http://{}", listener.local_addr().expect("address")),
            requests: Arc::default(),
        };
        let requests = Arc::clone(&server.requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.expect("connection");
                let mut reader = BufReader::new(&stream);
                let lines: Vec<String> = reader
                    .by_ref()
                    .lines()
                    .map(|line| line.expect("line"))
                    .take_while(|line| !line.is_empty())
                    .collect();
                let header = |wanted: &str| {
                    lines
                        .iter()
                        .filter_map(|line| line.split_once(": "))
                        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                        .map(|(_, value)| value.to_owned())
                };
                let length = header("content-length").map_or(0, |length| length.parse().expect("length"));
                let mut body = vec![0; length];
                reader.read_exact(&mut body).expect("body");
                let mut start = lines[0].split(' ').map(str::to_owned);
                let request = HttpRequest {
                    method: start.next().expect("method"),
                    path: start.next().expect("path"),
                    authorization: header("authorization").unwrap_or_default(),
                    body: serde_json::from_slice(&body).unwrap_or_default(),
                };
                let (status, body) = answer(&request);
                requests.lock().expect("requests").push(request);
                let body = body.to_string();
                write!(
                    stream,
                    "HTTP/1.1 {status} Answer\r\nLocation: /login\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .expect("answer");
            }
        });
        server
    }

    pub(crate) fn requests(&self) -> Vec<HttpRequest> {
        self.requests.lock().expect("requests").clone()
    }
}

/// A Jira with the account of Jane Doe and its issues.
pub(crate) struct FakeJira {
    pub(crate) site: String,
    status: Arc<Mutex<u16>>,
    server: FakeServer,
}

impl FakeJira {
    pub(crate) fn start(issues: &[serde_json::Value]) -> Self {
        let status = Arc::new(Mutex::new(200));
        let answered = Arc::clone(&status);
        let found = serde_json::json!({ "issues": issues });
        let server = FakeServer::start(move |request| {
            let body = if request.path == "/rest/api/2/myself" {
                serde_json::json!({ "displayName": "Jane Doe" })
            } else {
                found.clone()
            };
            (*answered.lock().expect("status"), body)
        });
        Self {
            site: server.address.clone(),
            status,
            server,
        }
    }

    pub(crate) fn answer_with(&self, status: u16) {
        *self.status.lock().expect("status") = status;
    }

    /// The path and the authorization of each request.
    pub(crate) fn requests(&self) -> Vec<(String, String)> {
        let requests = self.server.requests().into_iter();
        requests.map(|request| (request.path, request.authorization)).collect()
    }
}

/// A forge whose merge requests a test sets, recording the answers the agents post.
#[derive(Default)]
pub(crate) struct FakeForge {
    readings: Mutex<std::collections::HashMap<String, Result<ForgeReading, String>>>,
    replies: Mutex<Vec<(String, String, String)>>,
    /// The open threads, as the user reads them.
    threads: Mutex<Vec<ReviewThreadView>>,
    reads: AtomicUsize,
    changes: Mutex<std::collections::HashMap<String, Changes>>,
    merged: Mutex<Vec<(String, String, MergeOptions)>>,
    approvals: Mutex<Vec<(String, String, bool)>>,
    verdicts: Mutex<Vec<(String, ForgeVerdict)>>,
    issues: Mutex<Vec<ForgeIssue>>,
    assigned: Mutex<Vec<AssignedMergeRequest>>,
    advanced: Mutex<Vec<(String, Stage)>>,
    environment: Mutex<Option<String>>,
    /// The names last given to a field of a merge request, read back as its labels.
    labels: Mutex<Vec<String>>,
    /// When set, what the forge says to every question about a project.
    failure: Mutex<Option<String>>,
}

impl FakeForge {
    pub(crate) fn fail_with(&self, failure: Option<String>) {
        *self.failure.lock().expect("failure") = failure;
    }

    fn answer<T: Clone + Send + 'static>(&self, value: &Mutex<T>) -> ForgeFuture<T> {
        let answer = match self.failure.lock().expect("failure").clone() {
            Some(failure) => Err(failure),
            None => Ok(value.lock().expect("value").clone()),
        };
        Box::pin(async move { answer })
    }

    /// The issues Atlas asked to move, those the forge refused included.
    pub(crate) fn advanced(&self) -> Vec<(String, Stage)> {
        self.advanced.lock().expect("advanced").clone()
    }

    pub(crate) fn set_environment(&self, url: Option<String>) {
        *self.environment.lock().expect("environment") = url;
    }

    pub(crate) fn set_assigned(&self, assigned: Vec<AssignedMergeRequest>) {
        *self.assigned.lock().expect("assigned") = assigned;
    }

    pub(crate) fn set_threads(&self, threads: Vec<ReviewThreadView>) {
        *self.threads.lock().expect("threads") = threads;
    }

    pub(crate) fn set_issues(&self, issues: Vec<ForgeIssue>) {
        *self.issues.lock().expect("issues") = issues;
    }

    pub(crate) fn set_changes(&self, url: &str, changes: Changes) {
        let reference = parse_merge_request_url(url).expect("merge request link");
        self.changes
            .lock()
            .expect("changes")
            .insert(Self::key(&reference), changes);
    }

    /// Each merge request merged, with the commit it was merged at and what was done besides.
    pub(crate) fn merged(&self) -> Vec<(String, String, MergeOptions)> {
        self.merged.lock().expect("merged").clone()
    }

    /// Each approval given or taken back: the merge request, its commit and whether it was given.
    pub(crate) fn approvals(&self) -> Vec<(String, String, bool)> {
        self.approvals.lock().expect("approvals").clone()
    }

    /// What was posted of each merge request: the commit it is about, and the words.
    pub(crate) fn verdicts(&self) -> Vec<(String, ForgeVerdict)> {
        self.verdicts.lock().expect("verdicts").clone()
    }

    fn key(merge_request: &MergeRequestRef) -> String {
        format!(
            "{}/{}#{}",
            merge_request.host, merge_request.project, merge_request.number
        )
    }

    /// What the forge says of the merge request at `url` from now on.
    pub(crate) fn set(&self, url: &str, reading: Result<ForgeReading, String>) {
        let reference = parse_merge_request_url(url).expect("merge request link");
        self.readings
            .lock()
            .expect("readings")
            .insert(Self::key(&reference), reading);
    }

    /// Each answer posted: the thread, its body and the id the forge gave it.
    pub(crate) fn replies(&self) -> Vec<(String, String, String)> {
        self.replies.lock().expect("replies").clone()
    }

    pub(crate) fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

impl ForgeClient for FakeForge {
    fn read(&self, merge_request: MergeRequestRef) -> ForgeFuture<ForgeReading> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let reading = self
            .readings
            .lock()
            .expect("readings")
            .get(&Self::key(&merge_request))
            .cloned()
            .unwrap_or_else(|| Err("unknown merge request".to_owned()));
        Box::pin(async move { reading })
    }
    fn reply(&self, _merge_request: MergeRequestRef, thread_id: String, body: String) -> ForgeFuture<String> {
        let mut replies = self.replies.lock().expect("replies");
        let note_id = format!("answer-{}", replies.len() + 1);
        replies.push((thread_id, body, note_id.clone()));
        Box::pin(async move { Ok(note_id) })
    }
    fn threads(&self, _merge_request: MergeRequestRef) -> ForgeFuture<Vec<ReviewThreadView>> {
        self.answer(&self.threads)
    }
    fn resolve_thread(&self, _merge_request: MergeRequestRef, thread_id: String) -> ForgeFuture<()> {
        self.threads
            .lock()
            .expect("threads")
            .retain(|thread| thread.id != thread_id);
        self.answer(&Mutex::new(()))
    }
    fn changes(&self, merge_request: MergeRequestRef) -> ForgeFuture<Changes> {
        let changes = self
            .changes
            .lock()
            .expect("changes")
            .get(&Self::key(&merge_request))
            .cloned();
        Box::pin(async move { changes.ok_or_else(|| "unknown merge request".to_owned()) })
    }
    fn merge(
        &self,
        merge_request: MergeRequestRef,
        head_sha: String,
        _is_draft: bool,
        options: MergeOptions,
    ) -> ForgeFuture<()> {
        let key = Self::key(&merge_request);
        if let Some(Ok(reading)) = self.readings.lock().expect("readings").get_mut(&key) {
            reading.state = MergeRequestState::Merged;
            reading.is_merged_by_viewer = true;
        }
        self.merged.lock().expect("merged").push((key, head_sha, options));
        Box::pin(async { Ok(()) })
    }
    fn approve(&self, merge_request: MergeRequestRef, head_sha: String, is_approved: bool) -> ForgeFuture<()> {
        if self.failure.lock().expect("failure").is_none() {
            let key = Self::key(&merge_request);
            if let Some(Ok(reading)) = self.readings.lock().expect("readings").get_mut(&key) {
                let approvers = &mut reading.reviews.approvers;
                approvers.retain(|approver| !approver.is_viewer);
                if is_approved {
                    approvers.push(approver("jane", true));
                }
            }
            self.approvals
                .lock()
                .expect("approvals")
                .push((key, head_sha, is_approved));
        }
        self.answer(&Mutex::new(()))
    }
    fn post_verdict(
        &self,
        _merge_request: MergeRequestRef,
        head_sha: String,
        verdict: ForgeVerdict,
    ) -> ForgeFuture<()> {
        if self.failure.lock().expect("failure").is_none() {
            self.verdicts.lock().expect("verdicts").push((head_sha, verdict));
        }
        self.answer(&Mutex::new(()))
    }
    fn issues(&self, _project: ForgeProject) -> ForgeFuture<Vec<ForgeIssue>> {
        self.answer(&self.issues)
    }
    fn assigned(&self, _project: ForgeProject) -> ForgeFuture<Vec<AssignedMergeRequest>> {
        self.answer(&self.assigned)
    }
    fn advance_issue(&self, issue: IssueRef, stage: Stage, _last: Option<String>) -> ForgeFuture<Option<String>> {
        let ticket = format!("{}#{}", issue.project.path, issue.number);
        self.advanced.lock().expect("advanced").push((ticket, stage));
        self.answer(&Mutex::new(Some(format!("{stage:?}"))))
    }
    fn environment(&self, _merge_request: MergeRequestRef, _head_sha: String) -> ForgeFuture<Option<String>> {
        self.answer(&self.environment)
    }
    fn jobs(&self, _merge_request: MergeRequestRef, _head_sha: String) -> ForgeFuture<Vec<JobView>> {
        self.answer(&Mutex::new(Vec::new()))
    }
    fn file(&self, _merge_request: MergeRequestRef, sha: String, path: String) -> ForgeFuture<String> {
        self.answer(&Mutex::new(format!("{path} at {sha}")))
    }
    fn sides(&self, _merge_request: MergeRequestRef, sha: String, file: ChangedFile) -> ForgeFuture<FileSides> {
        self.answer(&Mutex::new(FileSides {
            before: file.previous_path.map(String::into_bytes),
            after: Some(format!("{} at {sha}", file.path).into_bytes()),
        }))
    }
    fn triage(&self, _merge_request: MergeRequestRef) -> ForgeFuture<TriageView> {
        let labels = self.labels.lock().expect("labels").clone();
        self.answer(&Mutex::new(TriageView {
            author: "jane".to_owned(),
            people: Vec::new(),
            labels: Vec::new(),
            assignees: Vec::new(),
            reviewers: Vec::new(),
            chosen_labels: labels,
            branches: Vec::new(),
            target: "main".to_owned(),
            viewer: None,
        }))
    }
    fn set_triage(&self, merge_request: MergeRequestRef, field: TriageField, names: Vec<String>) -> ForgeFuture<()> {
        if field == TriageField::Target {
            let mut readings = self.readings.lock().expect("readings");
            if let Some(Ok(reading)) = readings.get_mut(&Self::key(&merge_request)) {
                reading.target_branch = names.concat();
            }
        } else {
            *self.labels.lock().expect("labels") = names;
        }
        self.answer(&Mutex::new(()))
    }
}

impl Changes {
    /// Files by their path and their patch.
    pub(crate) fn of(files: &[(&str, &str)]) -> Self {
        let count = |patch: &str, sign| u32::try_from(patch.lines().filter(|line| line.starts_with(sign)).count());
        let files = files.iter().map(|(path, patch)| FileChange {
            path: (*path).to_owned(),
            previous_path: None,
            status: FileStatus::Changed,
            added: count(patch, '+').expect("lines"),
            removed: count(patch, '-').expect("lines"),
            patch: Some((*patch).to_owned()),
            is_test: false,
        });
        Self {
            files: files.collect(),
            is_whole: true,
        }
    }
}

/// An open merge request with a green pipeline and no thread: a test changes what it is about.
pub(crate) fn reading() -> ForgeReading {
    ForgeReading {
        title: "feat: relances".to_owned(),
        state: MergeRequestState::Open,
        head_sha: "abc123".to_owned(),
        pipeline: PipelineState::Success,
        failed_jobs: Vec::new(),
        threads: Vec::new(),
        target_branch: "main".to_owned(),
        has_conflicts: Some(false),
        is_merged_by_viewer: false,
        reviews: Reviews::default(),
    }
}

/// An approval of the last commit.
pub(crate) fn approver(login: &str, is_viewer: bool) -> ApproverView {
    ApproverView {
        login: login.to_owned(),
        is_viewer,
        is_on_head: true,
    }
}

pub(crate) fn thread(id: &str, last_note_id: &str) -> ForgeThread {
    ForgeThread {
        id: id.to_owned(),
        url: format!("https://gitlab.com/team/shop/-/merge_requests/7#note_{id}"),
        author: "reviewer".to_owned(),
        excerpt: format!("Remarque {id}"),
        path: Some("src/lib.rs".to_owned()),
        line: Some(12),
        last_note_id: last_note_id.to_owned(),
        last_note_at: "2026-01-01T10:00:00.000Z".to_owned(),
        notes: Vec::new(),
    }
}

pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A repository on `main` with one commit.
pub(crate) fn init_repository(path: &Path) {
    std::fs::create_dir_all(path).expect("repository folder");
    git(path, &["init", "--quiet", "--initial-branch=main"]);
    git(path, &["config", "user.email", "atlas@example.test"]);
    git(path, &["config", "user.name", "Atlas"]);
    git(path, &["commit", "--quiet", "--allow-empty", "-m", "init"]);
}

pub(crate) struct Env {
    _root: tempfile::TempDir,
    pub(crate) home: PathBuf,
    /// The repository agents are launched in.
    pub(crate) repo: PathBuf,
    pub(crate) claude_dir: PathBuf,
    pub(crate) clock: TestClock,
    pub(crate) store: Store,
    pub(crate) service: AgentService,
    pub(crate) terminals: Arc<FakeTerminals>,
    pub(crate) notifier: RecordingNotifier,
    pub(crate) forge: Arc<FakeForge>,
    pub(crate) config: AtlasConfig,
}

impl Env {
    pub(crate) fn new() -> Self {
        Self::inheriting(&[])
    }

    /// Like `new`, for a daemon started with these variables on top of the usual ones.
    pub(crate) fn inheriting(variables: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().expect("root");
        let repo = root.path().join("repos").join("shop");
        init_repository(&repo);
        // Every folder hangs from the path git reports for the repository: links resolved, as the
        // service compares them, and on Windows the form git writes rather than the verbatim one
        // `canonicalize` gives and git refuses.
        let repo = PathBuf::from(git(&repo, &["rev-parse", "--show-toplevel"]));
        let base = repo.ancestors().nth(2).expect("root").to_path_buf();
        let (home, claude_dir) = (base.join("home"), base.join("claude"));
        std::fs::create_dir_all(&home).expect("home");
        // The longest workflow the engine can run: every shipped brick in service.
        crate::catalogue::tests::keep_retired_bricks(&home);
        let clock = TestClock::new();
        let store = Store::in_memory(clock.clock()).expect("store");
        let terminals = Arc::new(FakeTerminals::default());
        let notifier = RecordingNotifier::default();
        let forge = Arc::new(FakeForge::default());
        let config = parse_config(CONFIG, "config.yml").expect("config");
        let service = AgentService::new(ServiceDeps {
            store: store.clone(),
            catalogue: LiveCatalogue::load(&home).expect("catalogue"),
            config: config.clone(),
            home: home.clone(),
            daemon_url: DAEMON_URL.to_owned(),
            token: TOKEN.to_owned(),
            hook_executable: HOOK_EXECUTABLE.to_owned(),
            launcher: Box::new(FakeLauncher(Arc::clone(&terminals))),
            notifier: Box::new(notifier.clone()),
            forge: Arc::clone(&forge) as Arc<dyn ForgeClient>,
            claude_dir: claude_dir.clone(),
            claude_state_path: base.join("claude.json"),
            environment: [("PATH", "/usr/bin"), ("CLAUDECODE", "1")]
                .iter()
                .chain(variables)
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect(),
            now: clock.clock(),
            close_delay: Duration::ZERO,
        });
        Self {
            _root: root,
            home,
            repo,
            claude_dir,
            clock,
            store,
            service,
            terminals,
            notifier,
            forge,
            config,
        }
    }

    pub(crate) fn catalogue(&self) -> Arc<Catalogue> {
        self.service.catalogue()
    }

    pub(crate) fn repo_path(&self) -> String {
        self.repo.to_string_lossy().into_owned()
    }

    /// What launches the usual agent of the tests; a test changes the fields it is about.
    pub(crate) fn launch_input(&self) -> CreateAgentInput {
        CreateAgentInput {
            ticket_ref: "PROJ-224".to_owned(),
            title: Some("Relances par e-mail".to_owned()),
            repo_path: Some(self.repo_path()),
            note: Some("délai de 7 jours".to_owned()),
            ..CreateAgentInput::default()
        }
    }

    pub(crate) async fn launch(&self, input: CreateAgentInput) -> AgentRecord {
        self.service.launch(input).await.expect("launch")
    }

    pub(crate) async fn launch_default(&self) -> AgentRecord {
        self.launch(self.launch_input()).await
    }

    pub(crate) async fn launch_with(&self, steps: &[&str]) -> AgentRecord {
        self.launch(CreateAgentInput {
            steps: Some(planned(steps)),
            ..self.launch_input()
        })
        .await
    }

    pub(crate) fn agent(&self, agent_id: &str) -> AgentRecord {
        self.store.require_agent(agent_id).expect("agent")
    }

    pub(crate) fn messages(&self) -> Vec<ChatMessage> {
        self.store.list_messages(None).expect("messages")
    }

    /// The card of the latest message of this kind.
    pub(crate) fn card_of(&self, kind: MessageKind) -> MessageCard {
        let found = self.messages().into_iter().rev().find(|message| message.kind == kind);
        found
            .and_then(|message| message.card)
            .unwrap_or_else(|| panic!("no {} card", kind.as_str()))
    }

    pub(crate) fn last_message(&self) -> ChatMessage {
        self.messages().pop().expect("a message")
    }

    /// The tools of the session of a thread, whose messages run a model that says nothing.
    pub(crate) fn tools(&self, thread: ThreadId) -> McpServer {
        let runner: ClaudeRunner = Arc::new(|_| Box::pin(async { Ok(ClaudeResult::default()) }));
        McpServer::Orchestrator(Hands {
            service: self.service.clone(),
            store: self.store.clone(),
            orchestrator: Orchestrator::new(
                self.store.clone(),
                self.service.clone(),
                runner,
                &self.config,
                self.clock.clock(),
            ),
            thread,
            actions: None,
        })
    }

    /// Has the service wake this test in place of the orchestrator.
    pub(crate) fn wakeups(&self) -> mpsc::UnboundedReceiver<Wakeup> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.service.wake(sender);
        receiver
    }

    /// Fields that satisfy a brick of the shipped catalogue, so a test can close any step.
    pub(crate) fn fields_for(&self, brick_id: &str, overrides: &[(&str, &str)]) -> CompleteStepInput {
        let mut fields: std::collections::HashMap<String, FieldValue> = self.catalogue()[brick_id]
            .expected_fields()
            .into_iter()
            .map(|(field, _)| (field.to_owned(), FieldValue::Text(format!("{field} de {brick_id}"))))
            .collect();
        for (field, value) in overrides {
            fields.insert((*field).to_owned(), FieldValue::Text((*value).to_owned()));
        }
        CompleteStepInput {
            fields,
            findings_above_threshold: None,
        }
    }

    /// Closes the agent's current step the way a well-behaved agent would, then lets the session switch run.
    pub(crate) async fn close_step(&self, agent_id: &str) -> String {
        self.close_review_step(agent_id, 0).await
    }

    /// Like `close_step`, with the findings a review pass reports.
    pub(crate) async fn close_review_step(&self, agent_id: &str, findings: u32) -> String {
        let agent = self.agent(agent_id);
        let overrides: &[(&str, &str)] = if agent.step_id == "ship" {
            &[("mrUrl", "https://gitlab.example/mr/1")]
        } else {
            &[]
        };
        let mut input = self.fields_for(&agent.step_id, overrides);
        if agent.step_id == "review" {
            input.findings_above_threshold = Some(findings);
        }
        let reply = self
            .service
            .complete_step(agent_id, input)
            .await
            .expect("complete_step");
        if self
            .agent(agent_id)
            .steps
            .iter()
            .any(|step| step.submitted_at.is_some() && step.state == StepState::Current)
        {
            self.approve_plan(agent_id).await;
        }
        settle().await;
        reply
    }

    /// The decision of the user on the plan the agent waits on, as the interface sends it.
    pub(crate) fn plan_decision(&self, agent_id: &str, decision: PlanDecision) -> PlanDecisionInput {
        let plan = to_agent_view(&self.agent(agent_id), &self.catalogue())
            .pending_plan
            .expect("pending plan");
        PlanDecisionInput {
            step_id: plan.step_id,
            version: plan.version,
            decision,
        }
    }

    pub(crate) async fn approve_plan(&self, agent_id: &str) {
        let input = self.plan_decision(agent_id, PlanDecision::Approve);
        self.service
            .decide_plan(agent_id, input)
            .await
            .expect("approve the plan");
    }

    pub(crate) async fn walk_to(&self, agent_id: &str, brick_id: &str) {
        for _ in 0..12 {
            if self.agent(agent_id).step_id == brick_id {
                return;
            }
            self.close_step(agent_id).await;
        }
        panic!("étape {brick_id} non atteinte");
    }

    /// The agent's workflow as `brick:state`, a later review pass as `brick#pass:state`.
    pub(crate) fn path(&self, agent_id: &str) -> Vec<String> {
        self.agent(agent_id)
            .steps
            .iter()
            .map(|step| {
                let pass = if step.pass > 1 {
                    format!("#{}", step.pass)
                } else {
                    String::new()
                };
                format!("{}{pass}:{}", step.brick_id, step.state.as_str())
            })
            .collect()
    }
}

/// Steps planned with the model and effort of their bricks.
pub(crate) fn planned(values: &[&str]) -> Vec<PlannedStep> {
    ids(values).into_iter().map(PlannedStep::from).collect()
}

pub(crate) fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

/// Lets the timers the service armed, and what the fake terminals reported, run.
pub(crate) async fn settle() {
    tokio::time::sleep(TIMER_SLACK).await;
}

/// The message of an expected refusal; anything else fails the test.
pub(crate) fn refusal<T: std::fmt::Debug>(result: crate::error::Result<T>) -> String {
    match result {
        Err(crate::error::Error::Refusal(message)) => message,
        other => panic!("refus attendu, obtenu {other:?}"),
    }
}
