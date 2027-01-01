// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Claude Code sessions: opening, closing and resuming them, and what their terminals show.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use foundry_pty::{PtyEvent, PtySize, TerminalMirror};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::brick::{Brick, Effort};
use crate::catalogue::{SKILLS_DIR, SUBAGENTS_DIR};
use crate::claude::{
    claude_env, with_plugin_skill, write_agent_settings, write_atlas_mcp_config, write_session_plugin,
};
use crate::clock::iso;
use crate::contract::{AgentStatus, MessageAction, MessageKind, TERMINAL_SCROLLBACK_LINES};
use crate::error::{Error, Result, refuse};
use crate::language::tr;
use crate::prompts::{
    NEW_STEP_PROMPT, PENDING_MESSAGE_PROMPT, RESUME_PROMPT, command_prompt, launch_prompt, previous_review_head,
};
use crate::server::agent_token;
use crate::session_link::{AGENT_MCP, AGENT_VARIABLE, SESSION_VARIABLE, TOKEN_VARIABLE, URL_VARIABLE};
use crate::store::{AgentPatch, AgentRecord, NewSession, StepPatch, StepRecord};
use crate::terminal::{INITIAL_SIZE, MAX_SIZE, SpawnRequest, Utf8Chunks};
use crate::text::strip_terminal_escapes;

/// Where the skills and the subagents of a session are, in the folder of its agent.
const PLUGIN_DIR: &str = "plugin";

use super::{AgentService, Alert, Anomaly, LiveSession, LiveState, TerminalEvent, Wakeup, blocking};

/// Why an agent that was at work is stopped once the daemon is back.
fn restart_reason() -> String {
    tr!(
        "Atlas a redémarré : la session de l'agent est fermée, rouvrez-la pour qu'il reprenne",
        "Atlas restarted: the session of the agent is closed, reopen it so that it resumes"
    )
}
/// Margin between a session's close and the opening of the next one.
const REOPEN_MARGIN: Duration = Duration::from_millis(100);
const BRACKETED_PASTE_START: &str = "\u{1b}[200~";
const BRACKETED_PASTE_END: &str = "\u{1b}[201~";
/// Delay between a pasted message and the Enter that sends it, so Claude Code has read the paste.
pub(super) const PASTE_SUBMIT_DELAY: Duration = Duration::from_millis(300);
const EFFORT_FLAG: &str = "--effort";
/// Claude Code reads the first for the main conversation and the second for everything else,
/// subagents included: a step session gets the TTL of its brick in both.
const CACHE_TTL_VARIABLES: [&str; 2] = ["CLAUDE_CODE_PROMPT_CACHE_TTL", "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL"];
/// Each can give some requests another TTL than the one asked for: no step session inherits them.
const OVERRIDING_CACHE_VARIABLES: [&str; 3] = [
    "FORCE_PROMPT_CACHING_5M",
    "CLAUDE_CODE_MESSAGES_PROMPT_CACHE_TTL",
    "ENABLE_PROMPT_CACHING_1H",
];

/// The user's `agentArgs`, followed or not by the effort of the step: a declared one replaces
/// theirs, so the session is told a single effort.
pub(super) fn session_agent_args(agent_args: &[String], effort: Option<Effort>) -> Vec<String> {
    let Some(effort) = effort else {
        return agent_args.to_vec();
    };
    let mut kept = Vec::new();
    let mut remaining = agent_args.iter();
    while let Some(argument) = remaining.next() {
        if argument == EFFORT_FLAG {
            // Its value goes with it.
            remaining.next();
        } else if !argument
            .strip_prefix(EFFORT_FLAG)
            .is_some_and(|rest| rest.starts_with('='))
        {
            kept.push(argument.clone());
        }
    }
    kept.extend([EFFORT_FLAG.to_owned(), effort.as_str().to_owned()]);
    kept
}

/// An argument as a shell would need it, to show a command line that can be read and rerun.
pub(super) fn quote_argument(argument: &str) -> String {
    let is_plain = !argument.is_empty()
        && argument
            .chars()
            .all(|character| character.is_alphanumeric() || "_@%+=:,./-".contains(character));
    if is_plain {
        argument.to_owned()
    } else {
        format!("'{}'", argument.replace('\'', "'\\''"))
    }
}

impl AgentService {
    /// Opens the session of the agent's current step: the session the step already ran in, else the
    /// brick's slash command in a fresh one, else the latest session of the brick's group and model
    /// (which knows the code already) unless the brick wants its own, else a fresh one. `is_fresh`
    /// skips every reuse.
    pub(super) fn open_step_session(
        &self,
        agent_id: &str,
        is_fresh: bool,
        prompt: Option<String>,
    ) -> Result<AgentRecord> {
        let agent = self.store().require_agent(agent_id)?;
        let step = self.require_current(&agent)?;
        let brick = &self.brick(&step.brick_id)?;
        // The daemon runs the step itself: the reading of the merge requests moves it on.
        if brick.watch.is_some() {
            return self.update(
                agent_id,
                AgentPatch {
                    status_reason: Some(Some(tr!("lit les MRs", "reading the MRs"))),
                    ..AgentPatch::default()
                },
            );
        }
        if self.needs_preparing(&agent, is_fresh)? {
            let (id, asked) = (agent_id.to_owned(), (agent.status, agent.archived_at.clone()));
            self.prepare_session(agent_id, move |service| {
                let agent = service.store().require_agent(&id)?;
                // Stopped or archived meanwhile: nobody wants a session that would start unattended.
                let is_unwanted = (agent.status == AgentStatus::Blocked || agent.archived_at.is_some())
                    && (agent.status, agent.archived_at) != asked;
                if is_unwanted || service.has_live_session(&id) {
                    return Ok(());
                }
                service.open_step_session_or_block(&id, is_fresh, prompt).map(drop)
            });
            return Ok(agent);
        }
        let own = match &step.session_id {
            Some(session_id) if !is_fresh => self.store().get_session(session_id)?,
            _ => None,
        };
        if let Some(own) = own {
            return self.start_session(
                &agent,
                step,
                brick,
                prompt.unwrap_or_else(|| RESUME_PROMPT.to_owned()),
                Some(own.id),
            );
        }
        if let Some(command) = &brick.command {
            // A rebase or an amend leaves the last head behind: a range from it would not be the fixes.
            let reviewed_head = previous_review_head(&agent, step)
                .filter(|head| self.checked_heads().get(agent_id) == Some(&((*head).to_owned(), true)));
            let command = if self.is_agent_from_outside(&agent)? {
                with_plugin_skill(command, &brick.skills)
            } else {
                command.clone()
            };
            let prompt = command_prompt(&agent, step, brick, &command, reviewed_head);
            return self.start_session(&agent, step, brick, prompt, None);
        }
        let shared = if is_fresh || brick.fresh_session {
            None
        } else {
            self.store()
                .find_group_session(&agent.id, &brick.session, &step.model, step.effort)?
        };
        if let Some(shared) = shared {
            return self.start_session(
                &agent,
                step,
                brick,
                prompt.unwrap_or_else(|| NEW_STEP_PROMPT.to_owned()),
                Some(shared.id),
            );
        }
        self.start_session(&agent, step, brick, launch_prompt(&agent), None)
    }

    pub(super) fn checked_heads(&self) -> MutexGuard<'_, HashMap<String, (String, bool)>> {
        self.0.checked_heads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether git has something to do before the session of the current step opens.
    fn needs_preparing(&self, agent: &AgentRecord, is_fresh: bool) -> Result<bool> {
        if self.are_folders_away(agent) {
            return Ok(true);
        }
        let Some(step) = agent
            .current_step()
            .filter(|step| is_fresh || step.session_id.is_none())
        else {
            return Ok(false);
        };
        let Some(head) = previous_review_head(agent, step) else {
            return Ok(false);
        };
        let is_checked = self
            .checked_heads()
            .get(&agent.id)
            .is_some_and(|(checked, _)| checked == head);
        Ok(!is_checked && self.brick(&step.brick_id)?.command.is_some())
    }

    /// Looks in the history for the commit a later review pass would start from.
    pub(super) async fn check_reviewed_head(&self, agent_id: &str) -> Result<()> {
        let agent = self.store().require_agent(agent_id)?;
        let head = agent.current_step().and_then(|step| previous_review_head(&agent, step));
        let Some(head) = head.map(str::to_owned) else {
            return Ok(());
        };
        let checked = blocking(move || {
            let is_held = foundry_git::is_ancestor(&agent.worktree_path, &head);
            (head, is_held)
        })
        .await?;
        self.checked_heads().insert(agent_id.to_owned(), checked);
        Ok(())
    }

    pub(super) fn agent_dir(&self, agent_id: &str) -> Result<PathBuf> {
        let dir = self.0.deps.home.join("agents").join(agent_id);
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    /// The MCP config and hook settings of the agent's sessions, written under `~/.atlas/agents/<id>`.
    /// The session in the address lets Atlas tell its calls from those of the next session.
    fn write_session_files(&self, agent: &AgentRecord, session_id: &str) -> Result<(String, String)> {
        let dir = self.agent_dir(&agent.id)?;
        let mcp_config = dir.join("mcp.json");
        let settings = dir.join("settings.json");
        let deps = &self.0.deps;
        write_atlas_mcp_config(
            &mcp_config,
            &format!("{}{AGENT_MCP}{}?session={session_id}", deps.daemon_url, agent.id),
            &agent_token(&deps.token, &agent.id),
        )?;
        let confined_to = self.is_agent_from_outside(agent)?.then(|| {
            let workspaces = agent.workspaces.iter().map(|workspace| workspace.worktree_path.clone());
            let plugin = dir.join(PLUGIN_DIR).to_string_lossy().into_owned();
            std::iter::once(plugin).chain(workspaces).collect::<Vec<_>>()
        });
        write_agent_settings(&settings, &deps.hook_executable, confined_to.as_deref())?;
        Ok((
            mcp_config.to_string_lossy().into_owned(),
            settings.to_string_lossy().into_owned(),
        ))
    }

    fn start_session(
        &self,
        agent: &AgentRecord,
        step: &StepRecord,
        brick: &Brick,
        prompt: String,
        resume_id: Option<String>,
    ) -> Result<AgentRecord> {
        if self.has_live_session(&agent.id) {
            refuse!(
                "l'agent {} a déjà une session ouverte",
                "the agent {} already has an open session",
                agent.ticket_ref
            );
        }
        let deps = &self.0.deps;
        let session_id = resume_id.clone().unwrap_or_else(|| Uuid::new_v4().to_string());
        let (mcp_config, settings) = self.write_session_files(agent, &session_id)?;
        // Agents run unattended in their own folder: no permission prompt stops them. One that reads
        // a text written outside has each risky action judged by Claude Code first.
        let is_confined = self.is_agent_from_outside(agent)?;
        let permission_mode = if is_confined { "auto" } else { "bypassPermissions" };
        let mut args: Vec<String> = match &resume_id {
            Some(resume_id) => vec!["--resume".to_owned(), resume_id.clone()],
            None => vec!["--session-id".to_owned(), session_id.clone()],
        };
        args.extend(
            [
                "--model",
                &step.model,
                "--mcp-config",
                &mcp_config,
                "--settings",
                &settings,
                "--allowedTools",
                "mcp__atlas",
                "--permission-mode",
                permission_mode,
            ]
            .map(str::to_owned),
        );
        if !brick.skills.is_empty() || !brick.subagent_types.is_empty() {
            let plugin = self.agent_dir(&agent.id)?.join(PLUGIN_DIR);
            write_session_plugin(
                &plugin,
                &deps.home.join(SKILLS_DIR),
                &brick.skills,
                &deps.home.join(SUBAGENTS_DIR),
                &brick.subagent_types,
            )?;
            args.extend(["--plugin-dir".to_owned(), plugin.to_string_lossy().into_owned()]);
        }
        // The settings of a confined session name them.
        for workspace in agent.workspaces.iter().filter(|_| !is_confined) {
            args.extend(["--add-dir".to_owned(), workspace.worktree_path.clone()]);
        }
        args.extend(session_agent_args(&deps.config.agent_args, step.effort));
        // --add-dir is variadic: without the separator it swallows the prompt.
        args.extend(["--".to_owned(), prompt.clone()]);
        let session_token = agent_token(&deps.token, &agent.id);
        let cache_ttl = brick.effective_cache_ttl();
        let accounts = self.forge_environment(agent)?;
        let mut variables = vec![
            (URL_VARIABLE, deps.daemon_url.as_str()),
            (TOKEN_VARIABLE, &session_token),
            (AGENT_VARIABLE, &agent.id),
            (SESSION_VARIABLE, &session_id),
        ];
        variables.extend(accounts.iter().map(|(name, value)| (*name, value.as_str())));
        let mut env = claude_env(&deps.environment, &variables);
        // Windows reads variable names in any case: no inherited spelling may stay next to ours.
        env.retain(|(key, _)| {
            !CACHE_TTL_VARIABLES
                .iter()
                .chain(&OVERRIDING_CACHE_VARIABLES)
                .any(|name| key.eq_ignore_ascii_case(name))
        });
        env.extend(CACHE_TTL_VARIABLES.map(|name| (name.to_owned(), cache_ttl.as_str().to_owned())));

        let token = self.0.next_token.fetch_add(1, Ordering::Relaxed);
        let reports = self.0.pty_reports.clone();
        let reporting_agent = agent.id.clone();
        let command_line = std::iter::once(&deps.config.claude_command)
            .chain(&args)
            .map(|argument| quote_argument(argument))
            .collect::<Vec<_>>()
            .join(" ");
        let request = SpawnRequest {
            command: deps.config.claude_command.clone(),
            args,
            cwd: agent.worktree_path.clone(),
            env,
            size: INITIAL_SIZE,
        };
        let process = deps
            .launcher
            .spawn(
                &request,
                Box::new(move |event| {
                    let _ = reports.send((reporting_agent.clone(), token, event));
                }),
            )
            .map_err(Error::Refusal)?;
        let live = Arc::new(LiveSession {
            token,
            session_id: session_id.clone(),
            group: brick.session.clone(),
            model: step.model.clone(),
            effort: step.effort,
            cache_ttl,
            skills: brick.skills.clone(),
            subagent_types: brick.subagent_types.clone(),
            command_line,
            process,
            state: Mutex::new(LiveState {
                atlas_prompts: vec![prompt],
                mirror: TerminalMirror::new(INITIAL_SIZE, TERMINAL_SCROLLBACK_LINES),
                decoder: Utf8Chunks::default(),
                is_idle_reported: false,
                pending_messages: Vec::new(),
            }),
        });
        self.live_sessions().insert(agent.id.clone(), Arc::clone(&live));
        let recorded = self.record_session(agent, step, brick, &session_id, resume_id.as_deref());
        if recorded.is_err() {
            // A session the registry does not know of would run unseen: it goes with the failure.
            self.live_sessions().remove(&agent.id);
            live.process.kill();
        }
        recorded
    }

    /// Records in the registry the session `start_session` just opened.
    fn record_session(
        &self,
        agent: &AgentRecord,
        step: &StepRecord,
        brick: &Brick,
        session_id: &str,
        resume_id: Option<&str>,
    ) -> Result<AgentRecord> {
        let session_id = session_id.to_owned();
        let is_known = match resume_id {
            Some(resume_id) => self.store().get_session(resume_id)?.is_some(),
            None => false,
        };
        if is_known {
            self.store().reopen_session(&session_id)?;
        } else {
            self.store().create_session(&NewSession {
                id: session_id.clone(),
                agent_id: agent.id.clone(),
                group: brick.session.clone(),
                model: step.model.clone(),
                effort: step.effort,
                step_id: step.brick_id.clone(),
            })?;
        }
        self.store().update_step(
            &step.id,
            StepPatch {
                session_id: Some(Some(session_id.clone())),
                ..StepPatch::default()
            },
        )?;
        self.update(
            &agent.id,
            AgentPatch {
                live_session_id: Some(Some(session_id)),
                stop_blocks: Some(0),
                ..AgentPatch::default()
            },
        )
    }

    /// What a session's terminal reported, handed over by its reading threads.
    pub(super) fn on_pty_event(&self, agent_id: &str, token: u64, event: PtyEvent) -> Result<()> {
        let live = self.live(agent_id).filter(|live| live.token == token);
        match (event, live) {
            (PtyEvent::Data(data), Some(live)) => {
                let text = {
                    let mut state = live.state();
                    state.mirror.write(&data);
                    state.decoder.push(&data)
                };
                if !text.is_empty() {
                    let _ = self.0.terminal.send(TerminalEvent::Output {
                        agent_id: agent_id.to_owned(),
                        data: text,
                    });
                }
                Ok(())
            }
            // What a session prints once Atlas closed it is of no use to anyone.
            (PtyEvent::Data(_), None) => Ok(()),
            (PtyEvent::Exit(code), Some(live)) => self.handle_exit(agent_id, &live, code),
            (PtyEvent::Exit(code), None) => {
                // A session Atlas closed: its end is told unless another one took its place meanwhile.
                if !self.has_live_session(agent_id) {
                    let _ = self.0.terminal.send(TerminalEvent::Exit {
                        agent_id: agent_id.to_owned(),
                        code,
                    });
                }
                Ok(())
            }
        }
    }

    /// A session that ended by itself: the agent loses it, and the orchestrator is woken if it was at work.
    fn handle_exit(&self, agent_id: &str, live: &LiveSession, code: Option<i32>) -> Result<()> {
        self.live_sessions().remove(agent_id);
        let _ = self.0.terminal.send(TerminalEvent::Exit {
            agent_id: agent_id.to_owned(),
            code,
        });
        let Some(agent) = self.store().get_agent(agent_id)? else {
            return Ok(());
        };
        let outcome = match code {
            Some(0) => "exited".to_owned(),
            Some(code) => format!("exited with code {code}"),
            None => "exited with code unknown".to_owned(),
        };
        self.store().end_session(&live.session_id, &outcome)?;
        if agent.live_session_id.as_deref() == Some(live.session_id.as_str()) {
            self.update(
                agent_id,
                AgentPatch {
                    live_session_id: Some(None),
                    ..AgentPatch::default()
                },
            )?;
        }
        if agent.is_reopened() {
            self.delivered_again(agent_id)?;
        } else if agent.status == AgentStatus::Working {
            self.send_wakeup(Wakeup::Anomaly(Anomaly::SessionDied {
                agent_id: agent_id.to_owned(),
                exit_code: code,
            }));
        }
        Ok(())
    }

    /// Closes the agent's session, at once or after `delay`; nothing happens when it has none.
    pub(super) fn close_session(&self, agent_id: &str, outcome: &str, delay: Duration) -> Result<()> {
        let Some(live) = self.live_sessions().remove(agent_id) else {
            return Ok(());
        };
        let session_id = live.session_id.clone();
        // Ended before the registry is written: a failed write must not leave a process nothing tracks.
        if delay.is_zero() {
            live.process.kill();
        } else {
            self.after(delay, move |_| live.process.kill());
        }
        self.store().end_session(&session_id, outcome)?;
        self.update(
            agent_id,
            AgentPatch {
                live_session_id: Some(None),
                ..AgentPatch::default()
            },
        )?;
        Ok(())
    }

    /// Closes the live session once its last tool reply is delivered, then opens the current step's session.
    pub(super) fn move_to_new_session(&self, agent_id: &str, outcome: &str) -> Result<()> {
        let close_delay = self.0.deps.close_delay;
        self.close_session(agent_id, outcome, close_delay)?;
        let agent_id = agent_id.to_owned();
        self.after(close_delay + REOPEN_MARGIN, move |service| {
            if let Err(error) = service.open_step_session_safely(&agent_id) {
                tracing::error!(
                    "{}",
                    tr!(
                        "ouverture de la session de {agent_id} : {error}",
                        "opening the session of {agent_id}: {error}"
                    )
                );
            }
        });
        Ok(())
    }

    /// What redraws the session's terminal as it stands, with everything it prints from then on;
    /// none when the agent has no open session.
    pub fn attach_terminal(&self, agent_id: &str) -> Option<(String, broadcast::Receiver<TerminalEvent>)> {
        let live = self.live(agent_id)?;
        // Nothing is printed between the snapshot and the subscription: both happen before the runtime moves on.
        let snapshot = live.state().mirror.snapshot();
        Some((snapshot, self.subscribe_terminal()))
    }

    pub fn write_to_terminal(&self, agent_id: &str, data: &str) {
        if let Some(live) = self.live(agent_id) {
            live.process.write(data.as_bytes());
        }
    }

    pub fn resize_terminal(&self, agent_id: &str, cols: u16, rows: u16) {
        if let Some(live) = self.live(agent_id) {
            let size = PtySize {
                cols: cols.min(MAX_SIZE.cols),
                rows: rows.min(MAX_SIZE.rows),
            };
            live.process.resize(size);
            live.state().mirror.resize(size);
        }
    }

    /// Whether `session_id` is the session the agent works in now, not one Atlas closed.
    pub fn is_live_session(&self, agent_id: &str, session_id: &str) -> Result<bool> {
        let agent = self.store().require_agent(agent_id)?;
        Ok(agent.live_session_id.as_deref() == Some(session_id) && self.has_live_session(agent_id))
    }

    pub fn has_live_session(&self, agent_id: &str) -> bool {
        self.live_sessions().contains_key(agent_id)
    }

    /// What the orchestrator sees of an open session: the command it was started with and the end of its screen.
    pub fn read_terminal(&self, agent_id: &str, line_count: usize) -> Result<(String, String)> {
        let agent = self.store().require_agent(agent_id)?;
        let Some(live) = self.live(agent_id) else {
            refuse!(
                "{} n'a pas de session ouverte : resume_agent la rouvre",
                "{} has no open session: resume_agent reopens it",
                agent.ticket_ref
            );
        };
        let screen = live.state().mirror.text(line_count);
        Ok((live.command_line.clone(), screen))
    }

    /// Types a message into the agent's session, as the user would: it is queued if the agent is
    /// busy. Without an open session, the session reopens and gets the message as it starts. An
    /// agent waiting for an answer or held gets one: it is back to work, as when the user types.
    pub fn send_to_agent(&self, agent_id: &str, text: &str) -> Result<AgentRecord> {
        let text = strip_terminal_escapes(text);
        let mut agent = self.store().require_agent(agent_id)?;
        if matches!(agent.status, AgentStatus::Waiting | AgentStatus::Blocked) {
            self.withdraw_plan(agent_id)?;
            agent = self.update(agent_id, self.back_to_work_patch(&agent))?;
        }
        if agent.status == AgentStatus::Done {
            self.note_settled_commits(&agent, true)?;
        }
        let Some(live) = self.live(agent_id) else {
            return self.resume(agent_id, Some(text));
        };
        if agent.status == AgentStatus::Done {
            agent = self.update(agent_id, Self::working_patch())?;
        }
        live.state().atlas_prompts.push(text.clone());
        // Pasted, so a line break does not send half the message; Enter goes once the paste is read.
        live.process
            .write(format!("{BRACKETED_PASTE_START}{text}{BRACKETED_PASTE_END}").as_bytes());
        self.after(PASTE_SUBMIT_DELAY, move |_| live.process.write(b"\r"));
        Ok(agent)
    }

    /// Opens the current step's session where a refusal has nobody to go back to (a timer) or would
    /// leave the agent half made (its launch): the agent is blocked and the user told instead.
    pub(super) fn open_step_session_safely(&self, agent_id: &str) -> Result<()> {
        // A workflow change or a resume may have opened the session while the timer was pending.
        if self.has_live_session(agent_id) {
            return Ok(());
        }
        // Stopped or archived meanwhile: nobody wants a session that would start unattended.
        let agent = self.store().require_agent(agent_id)?;
        if agent.status != AgentStatus::Working || agent.archived_at.is_some() {
            return Ok(());
        }
        let Err(error) = self.open_step_session_or_block(agent_id, false, None) else {
            return Ok(());
        };
        self.tell_session_failed(agent, &error)
    }

    pub(super) fn tell_session_failed(&self, agent: AgentRecord, error: &Error) -> Result<()> {
        let text = tr!(
            "La session de {} n'a pas pu s'ouvrir : {error}",
            "The session of {} could not open: {error}",
            agent.ticket_ref
        );
        let alert = Alert::new(MessageKind::SessionFailed, vec![MessageAction::Resume]).with_detail(&error.to_string());
        self.alert_user(&text, Some(&agent), alert)?;
        Ok(())
    }

    /// Opens the current step's session for a caller that gets the refusal back. An agent shown at
    /// work is blocked on it first: nothing moves an agent that works without a session.
    pub(super) fn open_step_session_or_block(
        &self,
        agent_id: &str,
        is_fresh: bool,
        prompt: Option<String>,
    ) -> Result<AgentRecord> {
        let error = match self.open_step_session(agent_id, is_fresh, prompt) {
            Ok(agent) => return Ok(agent),
            Err(error) => error,
        };
        self.block_on_failure(agent_id, &error)?;
        Err(error)
    }

    /// Shows an agent at work blocked on what kept its session from opening.
    pub(super) fn block_on_failure(&self, agent_id: &str, error: &Error) -> Result<AgentRecord> {
        let agent = self.store().require_agent(agent_id)?;
        if agent.status == AgentStatus::Working {
            return self.update(
                agent_id,
                AgentPatch {
                    status: Some(AgentStatus::Blocked),
                    status_reason: Some(Some(error.to_string())),
                    waiting_since: Some(Some(agent.waiting_since.unwrap_or_else(|| iso(self.now())))),
                    ..AgentPatch::default()
                },
            );
        }
        Ok(agent)
    }

    /// Reopens the agent's session where it stopped; `message` is handed to it as it starts.
    pub fn resume(&self, agent_id: &str, message: Option<String>) -> Result<AgentRecord> {
        let agent = self.store().require_agent(agent_id)?;
        if !self.has_live_session(agent_id) && self.needs_preparing(&agent, false)? {
            let id = agent_id.to_owned();
            self.prepare_session(agent_id, move |service| match message {
                Some(message) => service.send_to_agent(&id, &message).map(drop),
                None if service.has_live_session(&id) => Ok(()),
                None => service.resume(&id, None).map(drop),
            });
            return Ok(agent);
        }
        let prompt = message.as_ref().map(|_| PENDING_MESSAGE_PROMPT.to_owned());
        let agent = self.reopen(agent_id, prompt)?;
        if let (Some(message), Some(live)) = (message, self.live(agent_id)) {
            live.state().pending_messages.push(message);
        }
        Ok(agent)
    }

    fn reopen(&self, agent_id: &str, prompt: Option<String>) -> Result<AgentRecord> {
        let agent = self.store().require_agent(agent_id)?;
        if self.has_live_session(agent_id) {
            refuse!(
                "l'agent {} a déjà une session ouverte",
                "the agent {} already has an open session",
                agent.ticket_ref
            );
        }
        if agent.current_step().is_none() {
            let last = agent
                .steps
                .iter()
                .rev()
                .find(|candidate| candidate.session_id.is_some());
            let session = match last.and_then(|last| last.session_id.as_deref()) {
                Some(session_id) => self.store().get_session(session_id)?,
                None => None,
            };
            let (Some(last), Some(session)) = (last, session) else {
                refuse!(
                    "{} n'a aucune session à rouvrir",
                    "{} has no session to reopen",
                    agent.ticket_ref
                );
            };
            let prompt = prompt.unwrap_or_else(|| RESUME_PROMPT.to_owned());
            let reopened = self.start_session(&agent, last, &self.brick(&last.brick_id)?, prompt, Some(session.id))?;
            // Back at work for what it is asked, until its turn ends.
            if reopened.status == AgentStatus::Done {
                return self.update(agent_id, Self::working_patch());
            }
            return Ok(reopened);
        }
        // A blocked agent whose session is reopened goes back to work: held before a step, or stopped.
        if agent.status == AgentStatus::Blocked {
            self.update(agent_id, self.back_to_work_patch(&agent))?;
        }
        self.open_step_session_or_block(agent_id, false, prompt)
    }

    /// Starts a fresh session on the current step; next_step hands it the agent's file again.
    pub fn restart(&self, agent_id: &str) -> Result<AgentRecord> {
        let agent = self.store().require_agent(agent_id)?;
        if agent.current_step().is_none() {
            refuse!(
                "{} est livré : rouvre sa session avec resume_agent",
                "{} is delivered: reopen its session with resume_agent",
                agent.ticket_ref
            );
        }
        self.close_session(agent_id, "restarted by the orchestrator", Duration::ZERO)?;
        self.withdraw_plan(agent_id)?;
        self.update(agent_id, self.back_to_work_patch(&agent))?;
        self.open_step_session_or_block(agent_id, true, None)
    }

    /// Closes the session at the user's request. An agent at work is shown stopped: nothing
    /// would move it on, and its exit is no longer reported once Atlas closed the session itself.
    pub fn close(&self, agent_id: &str) -> Result<()> {
        let agent = self.store().require_agent(agent_id)?;
        let has_session = self.has_live_session(agent_id);
        self.close_session(agent_id, "closed by the user", Duration::ZERO)?;
        if agent.is_reopened() {
            self.delivered_again(agent_id)?;
        } else if has_session && agent.status == AgentStatus::Working && agent.current_step().is_some() {
            self.update(
                agent_id,
                AgentPatch {
                    status: Some(AgentStatus::Blocked),
                    status_reason: Some(Some(tr!(
                        "session fermée à votre demande : rouvrez-la pour qu'il reprenne",
                        "session closed at your request: reopen it so that it resumes"
                    ))),
                    waiting_since: Some(Some(agent.waiting_since.clone().unwrap_or_else(|| iso(self.now())))),
                    ..AgentPatch::default()
                },
            )?;
        }
        Ok(())
    }

    /// After a daemon restart no PTY survives: the sessions the store still believes live are
    /// closed, and an agent that was at work is shown stopped, since nothing will move it on until
    /// its session is reopened.
    pub fn recover_after_restart(&self) -> Result<()> {
        for agent in self.store().list_agents(true)? {
            if let Some(session_id) = &agent.live_session_id {
                self.store().end_session(session_id, "daemon restarted")?;
            }
            // A step the daemon runs itself needs no session: it goes on after the restart.
            let stopped = (agent.archived_at.is_none())
                .then(|| self.stopped_without_session(&agent, restart_reason()))
                .flatten();
            if agent.live_session_id.is_none() && stopped.is_none() {
                continue;
            }
            let mut patch = stopped.unwrap_or_default();
            if patch.status == Some(AgentStatus::Blocked) {
                self.interrupted().push_back(agent.id.clone());
            }
            patch.live_session_id = Some(None);
            self.update(&agent.id, patch)?;
        }
        // The calls that waited for the user ended with the daemon that held them.
        self.close_lost_confirmations()
    }

    /// What an agent shown at work or reopened becomes when no session backs it any more: a
    /// working agent is stopped with a reason, a reopened one goes back to done. `None` when the
    /// agent needs no change.
    pub(super) fn stopped_without_session(&self, agent: &AgentRecord, reason: String) -> Option<AgentPatch> {
        if agent.is_reopened() {
            return Some(AgentPatch {
                status: Some(AgentStatus::Done),
                status_reason: Some(None),
                waiting_since: Some(None),
                ..AgentPatch::default()
            });
        }
        // A step the daemon runs itself needs no session: it goes on.
        let is_watching = agent
            .current_step()
            .is_some_and(|step| self.brick(&step.brick_id).is_ok_and(|brick| brick.watch.is_some()));
        (agent.status == AgentStatus::Working && agent.current_step().is_some() && !is_watching).then(|| AgentPatch {
            status: Some(AgentStatus::Blocked),
            status_reason: Some(Some(reason)),
            waiting_since: Some(Some(iso(self.now()))),
            ..AgentPatch::default()
        })
    }

    pub fn shutdown(&self) {
        self.close_environments();
        let agent_ids: Vec<String> = self.live_sessions().keys().cloned().collect();
        for agent_id in agent_ids {
            if let Err(error) = self.close_session(&agent_id, "daemon stopped", Duration::ZERO) {
                tracing::error!(
                    "{}",
                    tr!(
                        "fermeture de la session de {agent_id} : {error}",
                        "closing the session of {agent_id}: {error}"
                    )
                );
            }
        }
    }
}
