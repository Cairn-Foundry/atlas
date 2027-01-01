// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Agent lifecycle: launching sessions, moving each agent through its own workflow, waiting for
//! the user, review passes and the end of life.
//!
//! The service is written for a single-threaded runtime: between two `.await` nothing else touches
//! the registry, so a sequence of reads and writes on an agent is atomic. The pseudo-terminals read
//! on threads of their own and hand what they print to the runtime through a channel.
//!
//! This file holds the shared state and what every part of the lifecycle needs; each submodule
//! adds the methods of one part to `AgentService`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use atlas_link::settings::{AUTO, KEEP_AWAKE, KEEP_AWAKE_NOW, MANUAL, NONE, NOTIFICATIONS};
use chrono::{DateTime, Utc};
use foundry_pty::{PtyEvent, TerminalMirror};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::brick::{Brick, CacheTtl, Effort};
use crate::catalogue::{
    Catalogue, LiveCatalogue, Refresh, apply_change, check_change, describe_change, described_brick, set_cache_ttl,
};
use crate::clock::Clock;
use crate::config::AtlasConfig;
use crate::contract::{
    AgentStatus, BrickInput, CardContent, CardKind, CardStep, CardView, CatalogueChange, CatalogueDecision,
    ChannelView, ChatMessage, DecisionView, MessageAction, MessageCard, MessageKind, MessageRole, OnboardingStep,
    PlannedLaunchView, TaskView, ThreadActivity, parse_repo_note,
};
use crate::error::{Error, Result, refuse};
use crate::forge::ForgeClient;
use crate::language::tr;
use crate::notifier::Notifier;
use crate::preview::Preview;
use crate::projects::ProjectRegistry;
use crate::setup::SetupResult;
use crate::store::{AgentPatch, AgentRecord, MessageExtras, StepRecord, Store};
use crate::terminal::{TerminalLauncher, TerminalProcess, Utf8Chunks};
use crate::workflow::require_brick;

mod approvals;
mod captures;
mod cards;
mod channels;
mod connections;
mod deliveries;
mod discussions;
mod disk;
mod feedback;
mod follow_ups;
mod habits;
mod hooks;
mod installs;
mod issues;
mod language;
mod launch;
mod launches;
mod merge_requests;
mod moments;
mod news;
mod own_reviews;
mod permissions;
mod plan;
mod plan_reviews;
mod points;
mod previews;
mod quota;
mod reports;
mod review_threads;
mod reviews;
mod scripts;
mod sessions;
mod settings;
mod steps;
mod supervision;
mod tasks;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod thread_tests;
mod tickets;
mod verdicts;
mod workspaces;

pub use cards::{SUGGESTION_LIMIT, ThreadMessage};
pub use follow_ups::FollowUp;
pub use habits::DueHabit;
pub use launches::ConditionInput;
pub use news::News;
pub use permissions::{Permission, Requester};
pub use plan::PlanEntry;
pub use points::brief_of;
pub use reports::tidy_board;
pub use scripts::ScriptCall;
pub use steps::CompleteStepInput;
#[cfg(test)]
pub use steps::FieldValue;
pub use tasks::Errand;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anomaly {
    Threshold {
        agent_id: String,
    },
    SessionDied {
        agent_id: String,
        exit_code: Option<i32>,
    },
    /// The session waits for input while the agent should be working: nothing will move it on.
    Idle {
        agent_id: String,
    },
}

impl Anomaly {
    pub fn agent_id(&self) -> &str {
        match self {
            Self::Threshold { agent_id } | Self::SessionDied { agent_id, .. } | Self::Idle { agent_id } => agent_id,
        }
    }
}

/// What an alert to the user is made of, besides its sentence.
struct Alert {
    kind: MessageKind,
    actions: Vec<MessageAction>,
    merge_requests: Vec<String>,
    detail: Option<String>,
    /// What a finished work leaves to read, in Markdown.
    report: Option<String>,
    suggestions: Vec<String>,
    /// The card of the agent it shows, which the user answers.
    card: Option<(CardKind, CardContent)>,
}

impl Alert {
    fn new(kind: MessageKind, actions: Vec<MessageAction>) -> Self {
        Self {
            kind,
            actions,
            merge_requests: Vec::new(),
            detail: None,
            report: None,
            suggestions: Vec::new(),
            card: None,
        }
    }

    fn with_card(mut self, kind: CardKind, content: CardContent) -> Self {
        self.card = Some((kind, content));
        self
    }

    fn with_detail(mut self, detail: &str) -> Self {
        self.detail = Some(detail.to_owned());
        self
    }
}

/// A step whose brick is validated by the orchestrator, waiting for its decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    /// Tells this request from a later one of the same agent.
    pub id: u64,
    pub agent_id: String,
    pub step_id: String,
}

/// What wakes the orchestrator outside the user's messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wakeup {
    Anomaly(Anomaly),
    Approval(ApprovalRequest),
    Errand(Errand),
    /// The user wrote this habit: work out when it applies.
    Habit(String),
    /// A work moved: put it in words for the main thread.
    News(News),
}

/// What the clients of the factory are told as it happens.
#[derive(Debug, Clone)]
pub enum Event {
    Agent(Box<AgentRecord>),
    /// The agent left the board.
    Archived(String),
    Message(Box<ChatMessage>),
    /// What the session of a thread is doing changed.
    Activity(ThreadActivity),
    /// A channel was opened, or anything the list shows of it changed.
    Channel(Box<ChannelView>),
    /// The user deleted a channel.
    ChannelRemoved(String),
    Card(Box<CardView>),
    /// The decisions or the planned launches of a channel changed: all of them.
    Notes {
        channel_id: String,
        decisions: Vec<DecisionView>,
        launches: Vec<PlannedLaunchView>,
    },
    /// A task was written down, or anything of it changed.
    Task(Box<TaskView>),
    /// A habit was written, or anything of it changed.
    Habits,
    /// What is used of the subscription, or a limit, changed.
    Quota,
    /// A merge request, or what was decided about it, changed.
    Deliveries,
    /// A setting changed.
    Settings,
    Onboarding(OnboardingStep),
    /// The user withdrew a message: the ids that left the thread.
    Withdrawn(Vec<String>),
    /// The user started a new conversation with the orchestrator.
    Reset,
    /// The factory changed language: the catalogue and every text to come are in the new one.
    Language,
    /// A brick was added, changed, disabled or enabled again.
    Catalogue,
    /// A project was declared or removed.
    Projects,
    /// The machine started or stopped being kept awake for the agents.
    KeepingAwake(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    Output { agent_id: String, data: String },
    Exit { agent_id: String, code: Option<i32> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ApprovalDecision {
    Approved,
    Rejected(String),
}

pub struct ServiceDeps {
    pub store: Store,
    pub catalogue: LiveCatalogue,
    pub config: AtlasConfig,
    pub home: PathBuf,
    /// Base URL the agents' MCP client and hooks use to reach the daemon.
    pub daemon_url: String,
    /// Shared secret sent by the agents' MCP client and hooks.
    pub token: String,
    /// Executable whose `hook` command Claude Code runs for the hooks of an agent session.
    pub hook_executable: String,
    pub launcher: Box<dyn TerminalLauncher>,
    pub notifier: Box<dyn Notifier>,
    /// What reads the merge requests of the agents on their forge, and answers their threads.
    pub forge: Arc<dyn ForgeClient>,
    /// Where Claude Code keeps its transcripts, read for what a step consumed.
    pub claude_dir: PathBuf,
    /// Claude Code's state file, where a repository is marked trusted.
    pub claude_state_path: PathBuf,
    /// Environment the agent sessions inherit.
    pub environment: Vec<(String, String)>,
    pub now: Clock,
    /// Delay before closing a session whose step just ended, so the MCP reply reaches it.
    pub close_delay: Duration,
}

struct LiveState {
    /// Prompts Atlas typed into the session (the first one, the orchestrator's): their UserPromptSubmit is not the user answering.
    atlas_prompts: Vec<String>,
    mirror: TerminalMirror,
    decoder: Utf8Chunks,
    /// An idle session is reported once, until the agent shows signs of work again.
    is_idle_reported: bool,
    /// Messages sent while the session was closed, handed over by its start hook.
    pending_messages: Vec<String>,
}

struct LiveSession {
    /// Tells this session from an earlier one of the same agent when its terminal reports.
    token: u64,
    session_id: String,
    /// Session group, model and effort the session was opened with: a later step may carry on in it.
    group: String,
    model: String,
    effort: Option<Effort>,
    /// Prompt cache TTL its process was started with.
    cache_ttl: CacheTtl,
    /// Skills and subagents the session was opened with: a later step that needs others opens its own.
    skills: Vec<String>,
    subagent_types: Vec<String>,
    /// The command line the session was started with, for whoever must understand why it misbehaves.
    command_line: String,
    process: Box<dyn TerminalProcess>,
    state: Mutex<LiveState>,
}

impl LiveSession {
    fn state(&self) -> MutexGuard<'_, LiveState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A dependency install Atlas runs in a worktree it created, while the agent starts its work.
#[derive(Clone)]
struct SetupRun {
    folder: String,
    command: String,
    log_path: String,
    /// None while the install runs.
    result: watch::Receiver<Option<SetupResult>>,
}

struct PendingApproval {
    id: u64,
    settle: oneshot::Sender<ApprovalDecision>,
}

type PtyReport = (String, u64, PtyEvent);

struct Inner {
    deps: ServiceDeps,
    projects: ProjectRegistry,
    live: Mutex<HashMap<String, Arc<LiveSession>>>,
    approvals: Mutex<HashMap<String, PendingApproval>>,
    setups: Mutex<HashMap<String, Vec<SetupRun>>>,
    /// The applications running for the user to try, by agent.
    previews: Mutex<HashMap<String, Preview>>,
    events: broadcast::Sender<Event>,
    terminal: broadcast::Sender<TerminalEvent>,
    wakeups: Mutex<Option<mpsc::UnboundedSender<Wakeup>>>,
    pty_reports: mpsc::UnboundedSender<PtyReport>,
    next_token: AtomicU64,
    is_keeping_awake: AtomicBool,
    /// The sessions that wait for the user to allow an action, by the card that asks him.
    confirmations: Mutex<HashMap<String, oneshot::Sender<Permission>>>,
    /// For each awaited merge request, its readings that failed in a row.
    failed_readings: Mutex<HashMap<String, u32>>,
    /// The agents a restart stopped at work, to resume as room allows.
    interrupted: Mutex<VecDeque<String>>,
    /// The agents stopped by the limit of the subscription, and when it is reset.
    paused: Mutex<HashMap<String, DateTime<Utc>>>,
    /// Why a server connected with a token could not be read the last time, by its address or host.
    connection_problems: Mutex<HashMap<String, String>>,
    /// Where each project an agent works in is pushed to, by its folder.
    remotes: Mutex<HashMap<String, Option<String>>>,
    /// The commit the last review of an agent read, and whether its history still holds it. Only
    /// there from the moment git tells until the session that needs it opens, without an await.
    checked_heads: Mutex<HashMap<String, (String, bool)>>,
    /// The comments of the user Atlas has yet to answer, counted by task.
    unanswered: Mutex<HashMap<String, usize>>,
    /// The digests asked for and not over yet, counted by task.
    digesting: Mutex<HashMap<String, usize>>,
    /// The channels whose name is being drawn from their first words.
    naming: Mutex<HashSet<String>>,
    /// Held while Atlas looks for the merge requests given to the user: two looks at once would
    /// review the same one twice.
    assigning: tokio::sync::Mutex<()>,
    /// Held while the folders of the agents are removed or made again.
    folders: tokio::sync::Mutex<()>,
    /// The folder being removed: a session must not open in it.
    leaving: Mutex<Option<String>>,
    scripts: Mutex<scripts::Scripts>,
    planning: Mutex<plan::Planning>,
}

pub const DEFAULT_CLOSE_DELAY: Duration = Duration::from_millis(1500);
const EVENT_CAPACITY: usize = 1024;
const TERMINAL_EVENT_CAPACITY: usize = 4096;

/// Runs blocking work (git, the file system) off the runtime thread.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| Error::internal(error.to_string()))
}

/// The agent factory. Cheap to clone: every clone drives the same agents.
#[derive(Clone)]
pub struct AgentService(Arc<Inner>);

impl AgentService {
    /// Builds the service; must be called from within the runtime that will run it.
    pub fn new(deps: ServiceDeps) -> Self {
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let (terminal, _) = broadcast::channel(TERMINAL_EVENT_CAPACITY);
        let (pty_reports, mut reports) = mpsc::unbounded_channel::<PtyReport>();
        let projects = ProjectRegistry::new(deps.store.clone(), events.clone());
        let service = Self(Arc::new(Inner {
            deps,
            projects,
            live: Mutex::new(HashMap::new()),
            approvals: Mutex::new(HashMap::new()),
            setups: Mutex::new(HashMap::new()),
            previews: Mutex::new(HashMap::new()),
            events,
            terminal,
            wakeups: Mutex::new(None),
            pty_reports,
            next_token: AtomicU64::new(1),
            is_keeping_awake: AtomicBool::new(false),
            confirmations: Mutex::new(HashMap::new()),
            failed_readings: Mutex::new(HashMap::new()),
            interrupted: Mutex::new(VecDeque::new()),
            paused: Mutex::new(HashMap::new()),
            connection_problems: Mutex::new(HashMap::new()),
            remotes: Mutex::new(HashMap::new()),
            checked_heads: Mutex::new(HashMap::new()),
            unanswered: Mutex::new(HashMap::new()),
            digesting: Mutex::new(HashMap::new()),
            naming: Mutex::new(HashSet::new()),
            assigning: tokio::sync::Mutex::default(),
            folders: tokio::sync::Mutex::default(),
            leaving: Mutex::default(),
            scripts: Mutex::default(),
            planning: Mutex::default(),
        }));
        let weak: Weak<Inner> = Arc::downgrade(&service.0);
        tokio::spawn(async move {
            while let Some((agent_id, token, event)) = reports.recv().await {
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                if let Err(error) = Self(inner).on_pty_event(&agent_id, token, event) {
                    tracing::error!(
                        "{}",
                        tr!(
                            "terminal de l'agent {agent_id} : {error}",
                            "terminal of the agent {agent_id}: {error}"
                        )
                    );
                }
            }
        });
        service
    }

    /// The catalogue in service, read again first if the user changed a brick file. A change that
    /// does not hold is refused, the user told why, and the catalogue he had stays.
    pub fn catalogue(&self) -> Arc<Catalogue> {
        match self.0.deps.catalogue.refresh() {
            Refresh::Unchanged => {}
            Refresh::Reloaded => {
                tracing::info!("{}", tr!("catalogue de briques relu", "catalogue of bricks read again"))
            }
            Refresh::Rejected(reason) => {
                let text = tr!(
                    "Les briques modifiées ne sont pas prises en compte, le catalogue précédent reste en service. {reason}",
                    "The changed bricks are not taken into account, the previous catalogue stays in service. {reason}"
                );
                if let Err(error) = self.report_to_user(&text, MessageKind::CatalogueRejected) {
                    tracing::error!(
                        "{}",
                        tr!(
                            "catalogue refusé ({reason}) : {error}",
                            "catalogue refused ({reason}): {error}"
                        )
                    );
                }
            }
        }
        self.0.deps.catalogue.current()
    }

    pub fn projects(&self) -> &ProjectRegistry {
        &self.0.projects
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.events.subscribe()
    }

    pub fn subscribe_terminal(&self) -> broadcast::Receiver<TerminalEvent> {
        self.0.terminal.subscribe()
    }

    /// Sends the anomalies and the steps waiting for a validation to whoever supervises: the orchestrator.
    pub fn wake(&self, wakeups: mpsc::UnboundedSender<Wakeup>) {
        *self.0.wakeups.lock().unwrap_or_else(PoisonError::into_inner) = Some(wakeups);
    }

    /// Whether the machine must be kept awake. In auto, an agent that waits for the user counts: its
    /// channel is not finished.
    pub fn should_keep_awake(&self, is_thread_busy: bool) -> Result<bool> {
        match self.setting(KEEP_AWAKE, None)?.as_str() {
            AUTO => Ok(is_thread_busy || self.active_agent_count()? > 0),
            MANUAL => self.is_on(KEEP_AWAKE_NOW, None),
            _ => Ok(false),
        }
    }

    /// Whether Atlas keeps the machine from sleeping on idle.
    pub fn is_keeping_awake(&self) -> bool {
        self.0.is_keeping_awake.load(Ordering::Relaxed)
    }

    pub fn set_keeping_awake(&self, is_keeping_awake: bool) {
        if self.0.is_keeping_awake.swap(is_keeping_awake, Ordering::Relaxed) != is_keeping_awake {
            self.emit(Event::KeepingAwake(is_keeping_awake));
        }
    }

    pub fn emit(&self, event: Event) {
        // Nobody listening is not an error: the registry holds the state a client reads when it connects.
        let _ = self.0.events.send(event);
    }

    fn send_wakeup(&self, wakeup: Wakeup) -> bool {
        self.0
            .wakeups
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|wakeups| wakeups.send(wakeup).is_ok())
    }

    fn store(&self) -> &Store {
        &self.0.deps.store
    }

    fn now(&self) -> DateTime<Utc> {
        (self.0.deps.now)()
    }

    fn live_sessions(&self) -> MutexGuard<'_, HashMap<String, Arc<LiveSession>>> {
        self.0.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn confirmations(&self) -> MutexGuard<'_, HashMap<String, oneshot::Sender<Permission>>> {
        self.0.confirmations.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn failed_readings(&self) -> MutexGuard<'_, HashMap<String, u32>> {
        self.0.failed_readings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn interrupted(&self) -> MutexGuard<'_, VecDeque<String>> {
        self.0.interrupted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn paused(&self) -> MutexGuard<'_, HashMap<String, DateTime<Utc>>> {
        self.0.paused.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn live(&self, agent_id: &str) -> Option<Arc<LiveSession>> {
        self.live_sessions().get(agent_id).cloned()
    }

    fn brick(&self, brick_id: &str) -> Result<Brick> {
        require_brick(&self.catalogue(), brick_id).cloned()
    }

    fn require_current<'a>(&self, agent: &'a AgentRecord) -> Result<&'a StepRecord> {
        match agent.current_step() {
            Some(step) => Ok(step),
            None => refuse!(
                "{} n'a aucune étape en cours",
                "{} has no current step",
                agent.ticket_ref
            ),
        }
    }

    /// A reopened agent works without a step: what it is asked does not reopen its workflow.
    fn require_not_delivered(&self, agent: &AgentRecord) -> Result<()> {
        if agent.status == AgentStatus::Done || agent.current_step().is_none() {
            refuse!("le travail est déjà livré", "the work is already delivered");
        }
        Ok(())
    }

    fn after(&self, delay: Duration, action: impl FnOnce(Self) + Send + 'static) {
        let service = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            action(service);
        });
    }

    /// The agent at work again, between two steps or once its workflow is over.
    fn working_patch() -> AgentPatch {
        AgentPatch {
            status: Some(AgentStatus::Working),
            status_reason: Some(None),
            ..AgentPatch::default()
        }
    }

    /// A reopened agent whose turn or session ended: its work stays delivered.
    fn delivered_again(&self, agent_id: &str) -> Result<AgentRecord> {
        self.update(
            agent_id,
            AgentPatch {
                status: Some(AgentStatus::Done),
                status_reason: Some(None),
                waiting_since: Some(None),
                ..AgentPatch::default()
            },
        )
    }

    fn update(&self, agent_id: &str, patch: AgentPatch) -> Result<AgentRecord> {
        let agent = self.store().update_agent(agent_id, patch)?;
        self.emit(Event::Agent(Box::new(agent.clone())));
        if !agent.merge_requests.is_empty() {
            self.emit(Event::Deliveries);
        }
        self.close_stale_cards(&agent)?;
        self.emit_channel(agent.channel.as_ref().map(|channel| channel.id.as_str()))?;
        Ok(agent)
    }

    fn post_message(&self, text: &str, agent_id: Option<&str>, extras: MessageExtras) -> Result<ChatMessage> {
        self.post_message_as(MessageRole::Assistant, text, agent_id, extras)
    }

    /// Adds a message to its thread, and tells the clients of it and of the channel it moves up.
    pub fn post_message_as(
        &self,
        role: MessageRole,
        text: &str,
        agent_id: Option<&str>,
        extras: MessageExtras,
    ) -> Result<ChatMessage> {
        let message = self.store().add_message(role, text, agent_id, extras)?;
        self.emit(Event::Message(Box::new(message.clone())));
        if let Some(channel_id) = &message.channel_id {
            self.touch_channel(channel_id)?;
        }
        Ok(message)
    }

    /// An agent offers something it just learnt to the memory of its project. Nothing is kept until
    /// the user says so: the message carries the button that saves it.
    pub fn propose_note(
        &self,
        agent_id: &str,
        note: &str,
        repo_name: Option<&str>,
        is_for_all_projects: bool,
    ) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        let Ok(clean_note) = parse_repo_note(note) else {
            refuse!(
                "note refusée : une seule ligne, 300 caractères au plus",
                "note refused: a single line, 300 characters at most"
            );
        };
        let repo = if is_for_all_projects {
            None
        } else {
            let found = match repo_name.filter(|name| !name.is_empty()) {
                Some(name) => self.projects().find_by_reference(name)?,
                None => self.projects().find_by_path(&agent.repo_path)?,
            };
            let Some(found) = found else {
                return Ok(
                    "This repository is not a project declared in Atlas: nothing to keep, go on with your work."
                        .to_owned(),
                );
            };
            Some(found)
        };
        let known_notes = match &repo {
            Some(repo) => repo.notes.clone(),
            None => self.projects().list_global_notes()?,
        };
        if known_notes.contains(&clean_note) {
            return Ok("This note is already in memory. Go on with your work.".to_owned());
        }
        let scope = repo.as_ref().map_or_else(
            || tr!("pour tous les projets", "for all the projects"),
            |repo| tr!("pour le projet {}", "for the project {}", repo.name),
        );
        let text = tr!(
            "L'agent qui travaille sur {} propose de retenir {scope} : {clean_note}",
            "The agent working on {} proposes to keep {scope}: {clean_note}",
            agent.ticket_ref
        );
        let save = MessageAction::SaveNote {
            repo: repo.map(|repo| repo.name),
            note: clean_note,
        };
        self.alert_user(&text, Some(&agent), Alert::new(MessageKind::Note, vec![save]))?;
        Ok(
            "Proposal passed on to the user, who will decide whether to keep it. Go on with your work without waiting."
                .to_owned(),
        )
    }

    /// A launch, decision or workflow message: the reason, with the agent's steps as they now stand.
    fn post_card(&self, kind: MessageKind, agent: &AgentRecord, reason: &str) -> Result<()> {
        let card = MessageCard {
            merge_requests: Vec::new(),
            detail: None,
            report: None,
            ticket_ref: agent.ticket().map(str::to_owned),
            steps: agent
                .steps
                .iter()
                .map(|step| CardStep {
                    name: step.name.clone(),
                    state: step.state,
                })
                .collect(),
        };
        let extras = MessageExtras {
            kind: Some(kind),
            card: Some(card),
            actions: vec![MessageAction::Session],
            ..MessageExtras::default()
        };
        self.post_message(reason, Some(&agent.id), extras)?;
        Ok(())
    }

    /// The card that follows merge requests of an agent as they go: pipeline, threads, loop.
    fn post_merge_request_card(&self, agent: &AgentRecord, urls: Vec<String>, text: &str) -> Result<()> {
        let extras = MessageExtras {
            kind: Some(MessageKind::MergeRequest),
            card: Some(MessageCard {
                ticket_ref: agent.ticket().map(str::to_owned),
                steps: Vec::new(),
                merge_requests: urls,
                detail: None,
                report: None,
            }),
            actions: vec![MessageAction::Session],
            ..MessageExtras::default()
        };
        self.post_message(text, Some(&agent.id), extras)?;
        Ok(())
    }

    /// A card that calls for the user: shown in the thread and notified by the system.
    /// An agent that calls again about what it already waits for only brings its card up to date.
    fn alert_user(&self, text: &str, agent: Option<&AgentRecord>, alert: Alert) -> Result<()> {
        let mut card_id = None;
        if let (Some(agent), Some((kind, content))) = (agent, alert.card) {
            let is_shown = self.store().open_card_of(&agent.id, kind)?.is_some();
            let shown = self.agent_card(agent, kind, content)?;
            if is_shown {
                return Ok(());
            }
            card_id = Some(shown.id);
        }
        let card = MessageCard {
            ticket_ref: agent.and_then(|agent| agent.ticket().map(str::to_owned)),
            steps: Vec::new(),
            merge_requests: alert.merge_requests,
            detail: alert.detail,
            report: alert.report,
        };
        let extras = MessageExtras {
            kind: Some(alert.kind),
            card: Some(card),
            actions: alert.actions,
            suggestions: alert.suggestions,
            card_id,
            ..MessageExtras::default()
        };
        self.notify_user_of(text, agent.map(|agent| agent.id.as_str()), extras)?;
        Ok(())
    }

    /// The orchestrator warns the user, it never relays the agent's words.
    pub fn warn_user(&self, text: &str, agent_id: Option<&str>) -> Result<ChatMessage> {
        let actions = if agent_id.is_some() {
            vec![MessageAction::Session]
        } else {
            Vec::new()
        };
        let extras = MessageExtras {
            actions,
            ..MessageExtras::default()
        };
        self.notify_user_of(text, agent_id, extras)
    }

    /// Shows the user a change to the catalogue the orchestrator proposes, once it holds: nothing
    /// is written before he validates it.
    pub fn propose_catalogue_change(&self, change: CatalogueChange, reason: &str) -> Result<String> {
        let reason = reason.trim();
        if reason.is_empty() {
            refuse!("reason : texte vide", "reason: empty text");
        }
        let deps = &self.0.deps;
        let catalogue = self.catalogue();
        check_change(&deps.home, &catalogue, &deps.config.default_steps, &change, false)?;
        let what = describe_change(&deps.home, &catalogue, &change);
        let text = tr!(
            "L'orchestrateur propose de {what}. {reason}",
            "The orchestrator proposes to {what}. {reason}"
        );
        let apply = MessageAction::ApplyCatalogueChange { change, decision: None };
        self.alert_user(
            &text,
            None,
            Alert::new(MessageKind::Catalogue, vec![apply]).with_detail(reason),
        )?;
        Ok("Proposal shown to the user: nothing changes until he has validated it in the chat. Do not wait for his answer.".to_owned())
    }

    /// The user's decision on the change the message `message_id` proposes: applied, checked again
    /// against the catalogue as it is now, or refused. The message keeps the decision, so the card
    /// shows it from then on; a change is decided once. Only the change the message holds is
    /// applied, never one sent along with the decision.
    pub fn decide_catalogue_change(&self, message_id: &str, decision: CatalogueDecision) -> Result<ChatMessage> {
        let Some(message) = self.store().get_message(message_id)? else {
            refuse!("message inconnu : {message_id}", "unknown message: {message_id}");
        };
        let mut actions = message.actions;
        let Some(MessageAction::ApplyCatalogueChange {
            change,
            decision: pending,
        }) = actions
            .iter_mut()
            .find(|action| matches!(action, MessageAction::ApplyCatalogueChange { .. }))
        else {
            refuse!(
                "ce message ne propose aucun changement du catalogue",
                "this message proposes no change of the catalogue"
            );
        };
        if let Some(made) = pending {
            let made = match made {
                CatalogueDecision::Applied => tr!("appliqué", "applied"),
                CatalogueDecision::Refused => tr!("refusé", "refused"),
            };
            refuse!("ce changement est déjà {made}", "this change is already {made}");
        }
        if decision == CatalogueDecision::Applied {
            let deps = &self.0.deps;
            apply_change(&deps.home, &self.catalogue(), &deps.config.default_steps, change)?;
            // Read at once, so the next run of the orchestrator already describes it.
            self.catalogue();
            self.emit(Event::Catalogue);
        }
        *pending = Some(decision);
        let message = self.store().set_message_actions(message_id, &actions)?;
        self.emit(Event::Message(Box::new(message.clone())));
        Ok(message)
    }

    /// Applies a change the user makes from the settings: the same checks as one the orchestrator
    /// proposes, without the proposal.
    fn change_catalogue(&self, change: &CatalogueChange) -> Result<()> {
        let deps = &self.0.deps;
        apply_change(&deps.home, &self.catalogue(), &deps.config.default_steps, change)?;
        self.catalogue();
        self.emit(Event::Catalogue);
        Ok(())
    }

    /// The user adds a brick of his own.
    pub fn create_brick(&self, input: &BrickInput) -> Result<()> {
        self.change_catalogue(&described_brick(&self.catalogue(), input)?)
    }

    /// The user puts a brick out of service, or back in.
    pub fn set_brick_enabled(&self, brick_id: &str, is_enabled: bool) -> Result<()> {
        let change = if is_enabled {
            CatalogueChange::Enable {
                id: brick_id.to_owned(),
            }
        } else {
            CatalogueChange::Disable {
                id: brick_id.to_owned(),
            }
        };
        self.change_catalogue(&change)
    }

    /// The user picks the prompt cache TTL of a brick from the settings, for the sessions it
    /// opens from then on.
    pub fn set_brick_cache_ttl(&self, brick_id: &str, cache_ttl: CacheTtl) -> Result<()> {
        set_cache_ttl(&self.0.deps.home, &self.catalogue(), brick_id, cache_ttl)?;
        self.catalogue();
        self.emit(Event::Catalogue);
        Ok(())
    }

    /// A failure of Atlas itself, about no agent.
    pub fn report_to_user(&self, text: &str, kind: MessageKind) -> Result<ChatMessage> {
        self.report_in_thread(text, kind, None)
    }

    /// The same in the thread of a channel, or in the main one without.
    pub fn report_in_thread(&self, text: &str, kind: MessageKind, channel_id: Option<&str>) -> Result<ChatMessage> {
        let extras = MessageExtras {
            kind: Some(kind),
            channel_id: channel_id.map(str::to_owned),
            ..MessageExtras::default()
        };
        self.notify_user_of(text, None, extras)
    }

    fn notify_user_of(&self, text: &str, agent_id: Option<&str>, extras: MessageExtras) -> Result<ChatMessage> {
        let message = self.post_message(text, agent_id, extras)?;
        self.notify(text)?;
        Ok(message)
    }

    /// A notification of the system, unless the user turned them off.
    pub fn notify(&self, text: &str) -> Result<()> {
        if self.setting(NOTIFICATIONS, None)? != NONE {
            self.0.deps.notifier.notify(atlas_link::CHANNEL.app_name(), text);
        }
        Ok(())
    }
}
