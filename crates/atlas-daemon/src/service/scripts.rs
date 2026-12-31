// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The scripts of the habits: a few lines of Python that look for something and wake a session only
//! when there is something to tell. What a script may do is what its run answers here.

use std::collections::{HashMap, HashSet};
use std::sync::{MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::contract::{AgentStatus, HabitState, MessageAction, MessageTopic};
use crate::error::{Error, Result, refuse};
use crate::forge::AssignedMergeRequest;
use crate::language::tr;
use crate::store::MessageExtras;
use crate::tools::{first_line, run_tool};

use super::reviews::read_commit;
use super::{AgentService, DueHabit, Event};

const RUNNER: &str = include_str!("../../assets/habit-runner.py");
/// The folder of the runner, under the folder of Atlas.
const RUNNER_FOLDER: &str = "scripts";
const PYTHONS: [&str; 3] = ["python3", "python", "py"];
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(15);
const RUN_TIMEOUT: Duration = Duration::from_secs(60);
const SCRIPT_MAX_CHARS: usize = 20_000;
/// What one run may say: past it, a loop went wrong rather than much happened.
const MOST_TOLD: usize = 20;
const TOLD_MAX_CHARS: usize = 2_000;
const MEMORY_MAX_CHARS: usize = 50_000;
/// A script that fails this many times in a row is stopped: until then the network may be to blame.
pub(super) const MOST_FAILURES: u8 = 3;

/// What a run of a script said and kept.
#[derive(Debug, Default)]
struct ScriptRun {
    told: Vec<String>,
    memory: Option<Value>,
}

/// The runs under way by their id, and the scripts a trial went through.
#[derive(Debug, Default)]
pub(super) struct Scripts {
    runs: HashMap<String, ScriptRun>,
    tried: HashSet<String>,
}

/// What a script asks Atlas.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "call", rename_all = "kebab-case")]
pub enum ScriptCall {
    MergeRequests,
    Deliveries,
    Tasks,
    Channels,
    Tell { text: String },
    Remember { memory: Value },
}

/// A merge request of someone else that concerns the master, as a script reads it. Without its title:
/// it is written by others, and what a script tells is read by a session that has tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScriptMergeRequest {
    url: String,
    reference: String,
    project: String,
    author: String,
    head_sha: String,
    updated_at: String,
    is_reviewer: bool,
    is_assignee: bool,
    is_author: bool,
    /// Whether a review by Atlas or an answer of the master is about its last commit.
    is_reviewed: bool,
    /// Whether an agent is reading it now.
    is_under_review: bool,
}

impl AgentService {
    fn scripts(&self) -> MutexGuard<'_, Scripts> {
        self.0.scripts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a script may be set to run by itself: only one that went through a trial.
    pub(super) fn check_script(&self, script: &str) -> Result<()> {
        if !self.scripts().tried.contains(script) {
            refuse!(
                "script : essayez-le d'abord avec try_habit_script, tel quel",
                "script: try it first with try_habit_script, exactly as it is"
            );
        }
        Ok(())
    }

    /// Runs a script for its author to judge: nothing it tells reaches the master, and what it wants
    /// to keep is not kept.
    pub async fn try_habit_script(&self, script: &str) -> Result<String> {
        let script = script.trim();
        if script.is_empty() || script.chars().count() > SCRIPT_MAX_CHARS {
            refuse!(
                "script : de 1 à {SCRIPT_MAX_CHARS} caractères",
                "script: from 1 to {SCRIPT_MAX_CHARS} characters"
            );
        }
        let (run, printed) = self.run_script(script, None, &[]).await?;
        self.scripts().tried.insert(script.to_owned());
        let mut lines = vec!["The script ran to its end. The master was told nothing.".to_owned()];
        lines.push(if run.told.is_empty() {
            "It told nothing: no session would have been woken.".to_owned()
        } else {
            format!("It would have woken you with:\n- {}", run.told.join("\n- "))
        });
        lines.extend(run.memory.map(|memory| format!("It would remember: {memory}")));
        lines.extend((!printed.is_empty()).then(|| format!("It printed, which only a trial shows:\n{printed}")));
        Ok(lines.join("\n"))
    }

    /// Runs the scripts of the habits whose moment came. Returned are the habits that still have
    /// something for a session: those a script had something to tell of, and those without one.
    pub async fn check_due_habits(&self, due: Vec<DueHabit>) -> Result<Vec<DueHabit>> {
        let mut kept = Vec::new();
        for mut habit in due {
            let Some(script) = habit.content.script.clone() else {
                kept.push(habit);
                continue;
            };
            let memory = habit.content.script_memory.as_ref();
            let ran = self.run_script(&script, memory, &habit.content.occurrences).await;
            let told = self.note_script_run(&habit.id, &script, ran.map(|(run, _)| run))?;
            if !told.is_empty() {
                habit.content.occurrences = told;
                kept.push(habit);
            }
        }
        Ok(kept)
    }

    /// Keeps what a run leaves, and stops the habit once its script fails for good. Returns what the
    /// script had to tell.
    fn note_script_run(&self, habit_id: &str, script: &str, ran: Result<ScriptRun>) -> Result<Vec<String>> {
        // Removed, turned off or given another script while this one ran.
        let habit = self.store().get_habit(habit_id)?;
        let Some(mut habit) = habit.filter(|habit| habit.content.script.as_deref() == Some(script)) else {
            return Ok(Vec::new());
        };
        let content = &mut habit.content;
        let mut told = Vec::new();
        let mut failure = None;
        match ran {
            Ok(run) => {
                content.script_failures = 0;
                content.script_memory = run.memory.or(content.script_memory.take());
                told = run.told;
            }
            Err(error) => {
                tracing::warn!("{} : {error}", content.text);
                content.script_failures += 1;
                if content.script_failures >= MOST_FAILURES {
                    content.state = HabitState::Unclear;
                    content.next_at = None;
                    let problem = tr!("Son script échoue : {error}", "Its script fails: {error}");
                    content.problem = Some(problem.clone());
                    failure = Some((content.text.clone(), problem));
                }
            }
        }
        self.store().save_habit(&habit)?;
        self.emit(Event::Habits);
        if let Some((text, problem)) = failure {
            let extras = MessageExtras {
                actions: vec![MessageAction::Habits],
                ..MessageExtras::notice(MessageTopic::Habit)
            };
            let words = tr!(
                "J'ai arrêté cette habitude : {text}\n{problem}",
                "I stopped this habit: {text}\n{problem}"
            );
            self.post_message(&words, None, extras)?;
        }
        Ok(told)
    }

    /// Whether a script has something to tell now.
    pub(super) async fn has_found(&self, script: &str) -> Result<bool> {
        let (run, _) = self.run_script(script, None, &[]).await?;
        Ok(!run.told.is_empty())
    }

    async fn run_script(&self, script: &str, memory: Option<&Value>, events: &[String]) -> Result<(ScriptRun, String)> {
        let deps = &self.0.deps;
        self.run_script_at(&deps.daemon_url, &deps.environment, script, memory, events)
            .await
    }

    /// Runs a script against the daemon at `daemon_url`. Returns what it did and what it printed.
    async fn run_script_at(
        &self,
        daemon_url: &str,
        environment: &[(String, String)],
        script: &str,
        memory: Option<&Value>,
        events: &[String],
    ) -> Result<(ScriptRun, String)> {
        let folder = self.0.deps.home.join(RUNNER_FOLDER);
        std::fs::create_dir_all(&folder)?;
        let runner = folder.join("habit-runner.py");
        std::fs::write(&runner, RUNNER)?;
        let python = find_python(environment).await?;
        let id = uuid::Uuid::new_v4().to_string();
        let input = json!({
            "url": format!("{daemon_url}{}{id}", crate::session_link::SCRIPTS),
            "token": crate::server::script_token(&self.0.deps.token, &id),
            "memory": memory.unwrap_or(&json!({})),
            "events": events,
            "script": script,
        });
        self.scripts().runs.insert(id.clone(), ScriptRun::default());
        // Isolated: neither the folder nor the variables of the user change what the script imports.
        let args = ["-I", &runner.to_string_lossy()];
        let output = run_tool(environment, python, &args, Some(input.to_string()), RUN_TIMEOUT).await;
        let run = self.scripts().runs.remove(&id).unwrap_or_default();
        let output = output.map_err(Error::Refusal)?;
        if !output.status.success() {
            return Err(Error::Refusal(first_line(&output)));
        }
        let printed = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Ok((run, printed.chars().take(TOLD_MAX_CHARS).collect()))
    }

    /// Answers what a script asks while it runs; none once its run is over.
    pub async fn answer_script(&self, run_id: &str, call: ScriptCall) -> Result<Option<Value>> {
        if !self.scripts().runs.contains_key(run_id) {
            return Ok(None);
        }
        let answer = match call {
            ScriptCall::MergeRequests => serde_json::to_value(self.merge_requests_for_script().await?)?,
            ScriptCall::Deliveries => self.deliveries_for_script()?,
            ScriptCall::Tasks => serde_json::to_value(self.tasks_for_sessions()?)?,
            ScriptCall::Channels => serde_json::to_value(self.channel_views(false)?)?,
            ScriptCall::Tell { text } => {
                let mut scripts = self.scripts();
                let Some(run) = scripts.runs.get_mut(run_id) else {
                    return Ok(None);
                };
                if run.told.len() >= MOST_TOLD {
                    refuse!(
                        "tell : {MOST_TOLD} appels au plus, regroupez ce que vous dites",
                        "tell: {MOST_TOLD} calls at most, gather what you say"
                    );
                }
                let text: String = text.trim().chars().take(TOLD_MAX_CHARS).collect();
                if !text.is_empty() {
                    run.told.push(text);
                }
                Value::Null
            }
            ScriptCall::Remember { memory } => {
                if !memory.is_object() || memory.to_string().chars().count() > MEMORY_MAX_CHARS {
                    refuse!(
                        "memory : un dictionnaire de {MEMORY_MAX_CHARS} caractères au plus",
                        "memory: a dictionary of {MEMORY_MAX_CHARS} characters at most"
                    );
                }
                if let Some(run) = self.scripts().runs.get_mut(run_id) {
                    run.memory = Some(memory);
                }
                Value::Null
            }
        };
        Ok(Some(answer))
    }

    /// The merge requests of others that concern the master, read on the forges now.
    async fn merge_requests_for_script(&self) -> Result<Vec<ScriptMergeRequest>> {
        let accounts = self.forge_accounts()?;
        let mut merge_requests = Vec::new();
        for project in self.projects().views().await? {
            let Some(source) = project.remote_url.as_deref().and_then(|url| accounts.project_of(url)) else {
                continue;
            };
            let found = self.0.deps.forge.assigned(source).await;
            // Said rather than left out: a script would take a forge it cannot read for nothing new.
            let found = found.map_err(|error| {
                Error::Refusal(tr!(
                    "{} illisible : {error}",
                    "{} could not be read: {error}",
                    project.name
                ))
            })?;
            for merge_request in found {
                merge_requests.push(self.merge_request_for_script(&project.name, merge_request)?);
            }
        }
        Ok(merge_requests)
    }

    fn merge_request_for_script(&self, project: &str, found: AssignedMergeRequest) -> Result<ScriptMergeRequest> {
        let head = Some(&found.head_sha);
        let (mut is_reviewed, mut is_under_review) = (false, false);
        for agent in self.store().list_agents(true)? {
            if agent
                .merge_requests
                .iter()
                .all(|merge_request| merge_request.url != found.url)
                || !self.is_reviewing(&agent)?
            {
                continue;
            }
            let content = self.store().delivery(&agent.id, &found.url)?;
            let is_done = agent.status == AgentStatus::Done;
            is_under_review |= !is_done && agent.archived_at.is_none();
            let assigned_sha = content.assignment.as_ref().map(|assignment| &assignment.reviewed_sha);
            let has_read = assigned_sha == head || read_commit(&agent) == head.map(String::as_str);
            is_reviewed |= (is_done && has_read)
                || content.answered.as_ref().map(|(sha, _)| sha) == head
                || content.published_sha.as_ref() == head
                || (!content.is_approved_by_atlas && content.approved_sha.as_ref() == head);
        }
        Ok(ScriptMergeRequest {
            url: found.url,
            reference: found.reference,
            project: project.to_owned(),
            author: found.author,
            head_sha: found.head_sha,
            updated_at: found.updated_at,
            is_reviewer: found.is_reviewer,
            is_assignee: found.is_assignee,
            is_author: found.is_author,
            is_reviewed,
            is_under_review,
        })
    }

    fn deliveries_for_script(&self) -> Result<Value> {
        let views = self.delivery_views()?.into_iter().map(|view| {
            json!({
                "url": view.url,
                "title": view.assigned.is_none().then_some(view.title),
                "project": view.project,
                "agentId": view.agent_id,
                "channelId": view.channel_id,
                "headSha": view.head_sha,
                "pipeline": view.pipeline,
                "risk": view.risk,
                "blocker": view.blocker,
                "hasConflicts": view.has_conflicts,
                "hasFeedback": view.has_feedback,
                "isApproved": view.approval.is_some(),
                "isMine": view.assigned.is_none(),
            })
        });
        Ok(views.collect())
    }
}

async fn find_python(environment: &[(String, String)]) -> Result<&'static str> {
    for python in PYTHONS {
        let answer = run_tool(environment, python, &["--version"], None, LOOKUP_TIMEOUT).await;
        if answer.is_ok_and(|output| output.status.success()) {
            return Ok(python);
        }
    }
    refuse!(
        "Python 3 est introuvable sur cette machine : installez-le pour qu'une habitude ait un script",
        "Python 3 was not found on this machine: install it for a habit to have a script"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tests::served_factory;
    use crate::testing::Env;

    async fn run(env: &Env, url: &str, script: &str, memory: Value) -> Result<(ScriptRun, String)> {
        let environment: Vec<_> = std::env::vars().collect();
        let events = ["the pipeline failed".to_owned()];
        env.service
            .run_script_at(url, &environment, script, Some(&memory), &events)
            .await
    }

    #[tokio::test]
    async fn a_script_reads_atlas_tells_and_remembers() {
        let (env, url) = served_factory().await;
        let script = "\
import atlas
seen = atlas.memory.get('seen', 0)
atlas.memory['seen'] = seen + 1
print(len(atlas.tasks()), atlas.events[0])
if not atlas.merge_requests():
    atlas.tell('Rien à relire')
";
        let (ran, printed) = run(&env, &url, script, json!({ "seen": 4 })).await.expect("a run");
        assert_eq!(ran.told, ["Rien à relire"]);
        assert_eq!(ran.memory, Some(json!({ "seen": 5 })));
        assert_eq!(printed, "0 the pipeline failed");
        assert!(env.service.scripts().runs.is_empty());
        assert!(env.messages().is_empty());
    }

    #[tokio::test]
    async fn a_script_can_neither_run_a_command_nor_write_nor_leave_the_machine() {
        let (env, url) = served_factory().await;
        let target = env.repo_path().replace('\\', "/");
        for script in [
            "import subprocess\nsubprocess.run(['git', '--version'])".to_owned(),
            "import os\nos.system('git --version')".to_owned(),
            format!("open('{target}/written', 'w')"),
            format!("import os\nos.remove('{target}/README.md')"),
            "import socket\nsocket.create_connection(('192.0.2.10', 80), 1)".to_owned(),
        ] {
            let refused = run(&env, &url, &script, json!({})).await.expect_err("refused");
            let refused = refused.to_string();
            assert!(refused.contains("may only read and call atlas"), "{script}: {refused}");
        }
        assert!(!std::path::Path::new(&env.repo_path()).join("written").exists());
    }

    #[tokio::test]
    async fn says_on_which_line_a_script_fails() {
        let (env, url) = served_factory().await;
        let failed = run(&env, &url, "import atlas\natlas.nothing()", json!({})).await;
        let failed = failed.expect_err("a failure").to_string();
        assert!(
            failed.contains("AttributeError") && failed.ends_with("line 2"),
            "{failed}"
        );
    }
}
