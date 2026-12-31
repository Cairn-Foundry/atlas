// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Following the merge requests of the agents on their forge: their state, their pipeline and
//! their open threads, read again as long as something may still change.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use chrono::{DateTime, Utc};

use crate::brick::Brick;
use crate::clock::{iso, parse_iso};
use crate::contract::{AgentStatus, MessageAction, MessageKind, MessageTopic, PipelineState, StepOutput, StepState};
use crate::error::{Result, refuse};
use crate::forge::{ForgeThread, parse_merge_request_url};
use crate::language::tr;
use crate::report::says_nothing;
use crate::store::{AgentPatch, AgentRecord, MergeRequestRecord, MessageExtras, StepRecord};
use crate::workflow::is_over_threshold;

use super::news::NewsEvent;
use super::steps::has_all_merged;
use super::{AgentService, Alert, Event};

/// Field a watch step writes: the feedback the next steps fix and answer.
pub(super) const FEEDBACK_FIELD: &str = "feedback";
/// How a line of the feedback that hands over a thread starts, up to the id of the thread.
const THREAD_LINE_START: &str = "- thread `";
/// Heads the files the agent must stop patching: the instructions of address-threads name it.
const REPEATED_FILES_HEADING: &str = "Files hit by two passes in a row:";

/// How often a merge request is read while it is awaited: a pipeline runs, or the agent waits for its feedback.
const AWAITED_INTERVAL: Duration = Duration::from_secs(30);
/// How often an open merge request nobody waits for is read, so the board stays true.
const IDLE_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Whether a merge request is to be read again now.
fn is_due(merge_request: &MergeRequestRecord, is_awaited: bool, now: DateTime<Utc>) -> bool {
    // Merged or closed and read since: nothing more will happen on it.
    if merge_request.state.is_some_and(|state| state.is_final()) && merge_request.read_error.is_none() {
        return false;
    }
    let Some(checked_at) = merge_request.checked_at.as_deref().and_then(parse_iso) else {
        return true;
    };
    let is_running = merge_request.pipeline == Some(PipelineState::Running);
    let interval = if is_awaited || is_running {
        AWAITED_INTERVAL
    } else {
        IDLE_INTERVAL
    };
    (now - checked_at).to_std().is_ok_and(|elapsed| elapsed >= interval)
}

/// The record without what changes at every reading: two readings that say the same are not news.
fn without_stamp(merge_request: &MergeRequestRecord) -> MergeRequestRecord {
    MergeRequestRecord {
        checked_at: None,
        ..merge_request.clone()
    }
}

impl AgentService {
    /// Reads again the merge requests that are due, and tells the clients of those that changed.
    pub async fn poll_merge_requests(&self) -> Result<()> {
        for agent in self.store().list_agents(false)? {
            self.poll_agent_merge_requests(&agent).await?;
        }
        self.renew_reviews()?;
        self.suggest_approvals()
    }

    async fn poll_agent_merge_requests(&self, agent: &AgentRecord) -> Result<()> {
        self.read_due_merge_requests(agent).await?;
        if let Err(error) = self.answer_new_feedback(&agent.id) {
            tracing::warn!("{} : {error}", agent.ticket_ref);
        }
        self.advance_watch(&agent.id).await
    }

    async fn read_due_merge_requests(&self, agent: &AgentRecord) -> Result<()> {
        let is_awaited = self.is_awaiting_merge_requests(agent);
        for merge_request in &agent.merge_requests {
            if parse_merge_request_url(&merge_request.url).is_some() && is_due(merge_request, is_awaited, self.now()) {
                self.read_merge_request(agent, merge_request).await?;
            }
        }
        Ok(())
    }

    /// Reads a merge request on its forge, and tells the clients when something of it changed.
    pub(super) async fn read_merge_request(
        &self,
        agent: &AgentRecord,
        merge_request: &MergeRequestRecord,
    ) -> Result<()> {
        let Some(reference) = parse_merge_request_url(&merge_request.url) else {
            return Ok(());
        };
        let reading = self.0.deps.forge.read(reference).await;
        if let Err(error) = &reading {
            tracing::warn!("{}: {error}", merge_request.url);
        }
        self.store().save_reading(&agent.id, &merge_request.url, &reading)?;
        if let Ok(reading) = &reading {
            self.follow_forge_approval(&agent.id, &merge_request.url, reading)?;
        }
        let Some(fresh) = self.store().get_agent(&agent.id)? else {
            return Ok(());
        };
        let read = fresh
            .merge_requests
            .iter()
            .find(|candidate| candidate.url == merge_request.url);
        if let Some(read) = read.filter(|read| without_stamp(read) != without_stamp(merge_request)) {
            self.note_merge_request_events(agent, merge_request, read)?;
            if merge_request.target_branch.is_some() && merge_request.target_branch != read.target_branch {
                self.forget_assessment(&agent.id, &merge_request.url)?;
            }
            // An agent still at work says it itself at the end of its workflow.
            let is_just_merged = merge_request.checked_at.is_some()
                && merge_request.state != read.state
                && has_all_merged(&fresh)
                && fresh.status == AgentStatus::Done;
            if is_just_merged {
                let text = if fresh.merge_requests.len() > 1 {
                    tr!("Les MR sont mergées.", "The MRs are merged.")
                } else {
                    tr!("La MR est mergée.", "The MR is merged.")
                };
                let extras = MessageExtras::notice(MessageTopic::Merge);
                self.post_message(&text, Some(&fresh.id), extras)?;
                // Merged by the user himself, he has nothing to learn from it.
                let is_his_doing = reading.as_ref().is_ok_and(|reading| reading.is_merged_by_viewer);
                if !is_his_doing && !self.is_reviewing(&fresh)? {
                    self.announce(&fresh, NewsEvent::Merged)?;
                }
            }
            // An agent archived during the reading stays off the board.
            if fresh.archived_at.is_none() {
                self.emit(Event::Agent(Box::new(fresh)));
                self.emit(Event::Deliveries);
            }
            if let Some(channel) = &agent.channel {
                self.touch_channel(&channel.id)?;
            }
        }
        if reading.is_ok() {
            self.assess_delivery(&agent.id, &merge_request.url).await?;
        }
        Ok(())
    }

    /// Whether the agent's workflow waits on its merge requests right now.
    fn is_awaiting_merge_requests(&self, agent: &AgentRecord) -> bool {
        self.watch_step(agent).is_some()
    }

    /// The current step of an agent at work when the daemon runs it, with its brick.
    fn watch_step<'a>(&self, agent: &'a AgentRecord) -> Option<(&'a StepRecord, Brick)> {
        if agent.status != AgentStatus::Working {
            return None;
        }
        let step = agent.current_step()?;
        let brick = self.brick(&step.brick_id).ok()?;
        brick.watch.is_some().then_some((step, brick))
    }

    /// Closes a step that gathers the feedback of the merge requests with what they say now: what
    /// comes later is for another round, no agent waits for it.
    pub(super) async fn advance_watch(&self, agent_id: &str) -> Result<()> {
        let Some(agent) = self.store().get_agent(agent_id)? else {
            return Ok(());
        };
        let Some((step, brick)) = self.watch_step(&agent) else {
            return Ok(());
        };
        let open = open_merge_requests(&agent);
        // Never read, a merge request says nothing: that is not a merge request without feedback.
        if let Some(unread) = open.iter().find(|merge_request| merge_request.state.is_none()) {
            let reason = match &unread.read_error {
                Some(error) => tr!(
                    "lecture de la MR impossible : {error}",
                    "the MR cannot be read: {error}"
                ),
                None => tr!("lit les MRs", "reading the MRs"),
            };
            let is_overdue = is_over_threshold(&brick, &agent, self.now()) && !agent.threshold_alerted;
            return self.wait_for_reading(&agent, reason, is_overdue);
        }
        let (text, findings) = if open.is_empty() {
            let text = "No open merge request to read: they are merged or closed, or none was opened.";
            (text.to_owned(), 0)
        } else {
            feedback(&open, self.previous_watch_feedback(&agent, step))
        };
        self.note_handed_over(&agent)?;
        let mut output = StepOutput::new();
        output.insert(FEEDBACK_FIELD.to_owned(), text);
        self.close_step(&agent.id, &step.id, output, Some(findings)).await?;
        Ok(())
    }

    /// Says why the feedback is not gathered yet; once `is_overdue`, stops the agent for the user.
    /// Resumed, it tries again without a second alert.
    fn wait_for_reading(&self, agent: &AgentRecord, reason: String, is_overdue: bool) -> Result<()> {
        if !is_overdue && agent.status_reason.as_ref() == Some(&reason) {
            return Ok(());
        }
        let mut patch = AgentPatch {
            status_reason: Some(Some(reason.clone())),
            ..AgentPatch::default()
        };
        if is_overdue {
            patch.status = Some(AgentStatus::Blocked);
            patch.waiting_since = Some(Some(iso(self.now())));
            patch.threshold_alerted = Some(true);
        }
        self.update(&agent.id, patch)?;
        if is_overdue {
            let text = tr!(
                "{} : {reason}. Que voulez-vous faire ?",
                "{}: {reason}. What do you want to do?",
                agent.ticket_ref
            );
            let alert = Alert::new(MessageKind::Hold, vec![MessageAction::Session]).with_detail(&reason);
            self.alert_user(&text, Some(agent), alert)?;
        }
        Ok(())
    }

    /// What the pass right before `step` handed over, none for a first pass.
    fn previous_watch_feedback<'a>(&self, agent: &'a AgentRecord, step: &StepRecord) -> Option<&'a str> {
        agent
            .steps
            .iter()
            .rev()
            .find(|candidate| {
                candidate.state == StepState::Done
                    && candidate.brick_id == step.brick_id
                    && candidate.pass + 1 == step.pass
            })?
            .output
            .as_ref()?
            .get(FEEDBACK_FIELD)
            .map(String::as_str)
    }

    /// What the user reads once Atlas stops handling the feedback by itself, after `summary`: the
    /// threads still waiting, the jobs still failing, what each pass tried and what he can do.
    pub(super) fn watch_hand_over(&self, agent: &AgentRecord, summary: &str) -> String {
        let open = open_merge_requests(agent);
        let mut lines = vec![summary.to_owned()];
        let threads: Vec<String> = open
            .iter()
            .flat_map(|merge_request| merge_request.pending_threads())
            .map(|thread| {
                let place = thread_place(thread).unwrap_or_else(|| tr!("général", "general"));
                tr!(
                    "- {place}, par {} : {}",
                    "- {place}, by {}: {}",
                    thread.author,
                    thread.url
                )
            })
            .collect();
        if !threads.is_empty() {
            lines.push(tr!("Threads en attente :", "Pending threads:"));
            lines.extend(threads);
        }
        let jobs: Vec<String> = open
            .iter()
            .filter(|merge_request| merge_request.pipeline == Some(PipelineState::Failed))
            .flat_map(|merge_request| &merge_request.failed_jobs)
            .map(|job| match &job.url {
                Some(url) => tr!("- {} : {url}", "- {}: {url}", job.name),
                None => format!("- {}", job.name),
            })
            .collect();
        if !jobs.is_empty() {
            lines.push(tr!("Jobs en échec :", "Failed jobs:"));
            lines.extend(jobs);
        }
        let mut attempts = Vec::new();
        let mut watch_pass = None;
        for step in agent.steps.iter().filter(|step| step.state == StepState::Done) {
            let Ok(brick) = self.brick(&step.brick_id) else {
                continue;
            };
            if brick.watch.is_some() {
                watch_pass = Some(step.pass);
            } else if brick.answers_threads
                && let Some(pass) = watch_pass
                && let Some(output) = &step.output
            {
                let field = |name: &str| match output.get(name) {
                    Some(text) if !says_nothing(text) => text.to_owned(),
                    _ => tr!("aucun", "none"),
                };
                attempts.push(tr!("Passe {pass}", "Pass {pass}"));
                attempts.push(tr!("Corrigé : {}", "Fixed: {}", field("fixed")));
                attempts.push(tr!("Décliné : {}", "Declined: {}", field("declined")));
            }
        }
        if !attempts.is_empty() {
            lines.push(tr!("Tentatives :", "Attempts:"));
            lines.extend(attempts);
        }
        lines.push(tr!(
            "Traiter les retours, dans Livraison, accorde une passe de plus.",
            "Handling the feedback, under Deliveries, grants one more pass."
        ));
        lines.join("\n")
    }

    /// The agent answers a thread of one of its merge requests; without `body`, nothing is posted
    /// and the thread waits for nobody until someone writes in it again.
    pub async fn reply_to_thread(&self, agent_id: &str, thread_id: &str, body: Option<&str>) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        let found = agent.merge_requests.iter().find_map(|merge_request| {
            let thread = merge_request.threads.iter().find(|thread| thread.id == thread_id)?;
            Some((merge_request, thread, parse_merge_request_url(&merge_request.url)?))
        });
        let Some((merge_request, thread, reference)) = found else {
            refuse!(
                "thread inconnu : {thread_id}. Les ids des threads ouverts sont dans la section feedback du dossier.",
                "unknown thread: {thread_id}. The ids of the open threads are in the feedback section of the file."
            );
        };
        let url = merge_request.url.clone();
        let (note_id, outcome) = match body {
            None => (
                thread.last_note_id.clone(),
                "Thread closed without an answer: nothing was posted.",
            ),
            Some(body) => match self
                .0
                .deps
                .forge
                .reply(reference, thread_id.to_owned(), body.to_owned())
                .await
            {
                Ok(note_id) => (note_id, "Answer posted in the thread."),
                Err(error) => refuse!("réponse non publiée : {error}", "answer not posted: {error}"),
            },
        };
        self.store()
            .record_answer(agent_id, &url, thread_id, &note_id, body.is_none())?;
        self.emit(Event::Agent(Box::new(self.store().require_agent(agent_id)?)));
        Ok(outcome.to_owned())
    }

    /// The threads the feedback of the last watch pass handed over that are still open and that
    /// the agent has not answered since: a step that answers threads does not close before.
    pub(super) fn unanswered_threads(&self, agent: &AgentRecord) -> Vec<String> {
        let Some(pass) = agent.steps.iter().rev().find(|step| {
            step.state == StepState::Done && self.brick(&step.brick_id).is_ok_and(|brick| brick.watch.is_some())
        }) else {
            return Vec::new();
        };
        let feedback = pass
            .output
            .as_ref()
            .and_then(|output| output.get(FEEDBACK_FIELD))
            .cloned()
            .unwrap_or_default();
        let since = pass.ended_at.clone().unwrap_or_default();
        agent
            .merge_requests
            .iter()
            .flat_map(|merge_request| {
                merge_request.threads.iter().filter(|thread| {
                    feedback.contains(&thread_marker(&thread.id))
                        && merge_request
                            .answers
                            .get(&thread.id)
                            .is_none_or(|answer| answer.answered_at < since)
                })
            })
            .map(|thread| thread.id.clone())
            .collect()
    }
}

/// The merge requests of the agent that may still get feedback: on a forge Atlas reads, neither merged nor closed.
pub(super) fn open_merge_requests(agent: &AgentRecord) -> Vec<&MergeRequestRecord> {
    agent
        .merge_requests
        .iter()
        .filter(|merge_request| parse_merge_request_url(&merge_request.url).is_some())
        .filter(|merge_request| !merge_request.state.is_some_and(|state| state.is_final()))
        .collect()
}

/// Where a thread points, none for one on the merge request as a whole.
fn thread_place(thread: &ForgeThread) -> Option<String> {
    let path = thread.path.as_ref()?;
    Some(match thread.line {
        Some(line) => format!("{path}:{line}"),
        None => path.clone(),
    })
}

/// How the feedback names a thread, so the answers can be checked against it.
fn thread_marker(thread_id: &str) -> String {
    format!("thread `{thread_id}`")
}

/// For each merge request of a feedback, the files its threads were on. Read back from the text,
/// which is all a pass keeps of what it handed over.
fn handed_over_paths(feedback: &str) -> HashMap<&str, HashSet<&str>> {
    let mut paths: HashMap<&str, HashSet<&str>> = HashMap::new();
    let mut url = None;
    for line in feedback.lines() {
        if let Some(heading) = line.strip_prefix("### ") {
            let titled = heading.strip_suffix(')').and_then(|heading| heading.rsplit_once(" ("));
            url = Some(titled.map_or(heading, |(_, url)| url));
        } else if let Some(url) = url
            && let Some(thread) = line.strip_prefix(THREAD_LINE_START)
            && let Some((_, rest)) = thread.split_once("`, ")
            && let Some((place, _)) = rest.split_once(", by ")
            && place != "general"
        {
            let path = match place.rsplit_once(':') {
                Some((path, number)) if number.parse::<u64>().is_ok() => path,
                _ => place,
            };
            paths.entry(url).or_default().insert(path);
        }
    }
    paths
}

/// What a watch pass hands over: for each merge request, its failed jobs and its threads waiting
/// for an answer, with the count of findings they make. The files a thread was already on in
/// `previous`, the feedback of the pass before, are named apart.
fn feedback(open: &[&MergeRequestRecord], previous: Option<&str>) -> (String, u32) {
    let previous_paths = previous.map(handed_over_paths).unwrap_or_default();
    let mut lines = Vec::new();
    let mut findings = 0u32;
    for merge_request in open {
        let pending: Vec<_> = merge_request.pending_threads().collect();
        lines.push(format!(
            "### {}",
            merge_request.title.as_deref().map_or_else(
                || merge_request.url.clone(),
                |title| format!("{title} ({})", merge_request.url)
            )
        ));
        if let Some(error) = &merge_request.read_error {
            lines.push(format!(
                "The forge could not be read ({error}): what follows may be out of date."
            ));
        }
        let pipeline = merge_request.pipeline;
        if pipeline == Some(PipelineState::Failed) {
            findings += u32::try_from(merge_request.failed_jobs.len().max(1)).unwrap_or(u32::MAX);
            lines.push("Pipeline failed. Failed jobs:".to_owned());
            lines.extend(merge_request.failed_jobs.iter().map(|job| match &job.url {
                Some(url) => format!("- {}: {url}", job.name),
                None => format!("- {}", job.name),
            }));
            if merge_request.failed_jobs.is_empty() {
                lines.push("- (the forge names none: read the pipeline of the merge request)".to_owned());
            }
        } else {
            let state = match pipeline {
                Some(PipelineState::Success) => "Pipeline green.",
                Some(PipelineState::Running) => "Pipeline still running.",
                _ => "No finished pipeline.",
            };
            lines.push(state.to_owned());
        }
        if pending.is_empty() {
            lines.push("No thread waits for an answer.".to_owned());
        } else {
            findings += u32::try_from(pending.len()).unwrap_or(u32::MAX);
            lines.push("Threads waiting for an answer:".to_owned());
            for thread in &pending {
                let place = thread_place(thread).unwrap_or_else(|| "general".to_owned());
                lines.push(format!(
                    "{THREAD_LINE_START}{}`, {place}, by {}, {}",
                    thread.id, thread.author, thread.url
                ));
                lines.extend(thread.excerpt.lines().map(|line| format!("  > {line}")));
            }
        }
        if let Some(hit_before) = previous_paths.get(merge_request.url.as_str()) {
            let mut repeated: BTreeMap<&str, Vec<String>> = BTreeMap::new();
            for thread in &pending {
                if let Some(path) = thread.path.as_deref().filter(|path| hit_before.contains(path)) {
                    repeated.entry(path).or_default().push(thread_marker(&thread.id));
                }
            }
            if !repeated.is_empty() {
                lines.push(REPEATED_FILES_HEADING.to_owned());
                lines.extend(
                    repeated
                        .iter()
                        .map(|(path, threads)| format!("- {path}: {}", threads.join(", "))),
                );
            }
        }
    }
    (lines.join("\n"), findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{MergeRequestState, PipelineState};

    fn record(
        state: Option<MergeRequestState>,
        pipeline: Option<PipelineState>,
        checked_at: Option<&str>,
    ) -> MergeRequestRecord {
        MergeRequestRecord {
            url: "https://github.com/cairn/shop/pull/1".to_owned(),
            state,
            pipeline,
            checked_at: checked_at.map(str::to_owned),
            ..MergeRequestRecord::default()
        }
    }

    #[test]
    fn reads_a_merge_request_again_sooner_while_something_runs() {
        let now = parse_iso("2026-01-01T10:01:00.000Z").expect("now");
        let minute_ago = Some("2026-01-01T10:00:00.000Z");
        let open = Some(MergeRequestState::Open);
        assert!(is_due(&record(None, None, None), false, now));
        assert!(!is_due(
            &record(open, Some(PipelineState::Success), minute_ago),
            false,
            now
        ));
        assert!(is_due(
            &record(open, Some(PipelineState::Success), minute_ago),
            true,
            now
        ));
        assert!(is_due(
            &record(open, Some(PipelineState::Running), minute_ago),
            false,
            now
        ));
        assert!(!is_due(
            &record(Some(MergeRequestState::Merged), None, Some("2025-01-01T00:00:00.000Z")),
            true,
            now
        ));
    }

    #[test]
    fn heads_the_feedback_with_the_lines_the_board_reads_the_reason_of_a_pass_from() {
        let mut merge_request = record(None, Some(PipelineState::Failed), None);
        merge_request.threads = vec![ForgeThread {
            id: "a".to_owned(),
            url: "https://github.com/cairn/shop/pull/1#a".to_owned(),
            author: "reviewer".to_owned(),
            excerpt: "Rename it".to_owned(),
            path: None,
            line: None,
            last_note_id: "1".to_owned(),
            last_note_at: "2026-01-01T10:00:00.000Z".to_owned(),
            notes: Vec::new(),
        }];
        // atlas-desktop/src/workflow.rs looks for these two headings: change them there too.
        let (text, _) = feedback(&[&merge_request], None);
        assert!(text.lines().any(|line| line.starts_with("Pipeline failed.")));
        assert!(text.lines().any(|line| line == "Threads waiting for an answer:"));

        let quiet = record(None, Some(PipelineState::Success), None);
        let (text, _) = feedback(&[&quiet], None);
        assert!(!text.contains("Pipeline failed.") && !text.contains("Threads waiting for an answer:"));
    }

    /// An open merge request whose threads, one for each `(id, path)`, wait for an answer.
    fn commented(url: &str, threads: &[(&str, Option<&str>)]) -> MergeRequestRecord {
        MergeRequestRecord {
            url: url.to_owned(),
            title: Some("feat: reminders (second try)".to_owned()),
            threads: threads
                .iter()
                .map(|(id, path)| ForgeThread {
                    path: path.map(str::to_owned),
                    ..crate::testing::thread(id, "1")
                })
                .collect(),
            ..record(None, Some(PipelineState::Success), None)
        }
    }

    const SHOP: &str = "https://github.com/cairn/shop/pull/1";
    const WEB: &str = "https://github.com/cairn/web/pull/3";

    /// The section of the files hit twice in the feedback that follows `before`.
    fn repeated_files(before: &[&MergeRequestRecord], after: &[&MergeRequestRecord]) -> Option<String> {
        let (previous, _) = feedback(before, None);
        let (text, _) = feedback(after, Some(&previous));
        text.split_once(REPEATED_FILES_HEADING)
            .map(|(_, section)| section.trim().to_owned())
    }

    #[test]
    fn flags_a_file_hit_by_two_passes_in_a_row_with_its_threads() {
        let before = commented(SHOP, &[("a", Some("src/a, b.rs"))]);
        let after = commented(
            SHOP,
            &[
                ("b", Some("src/a, b.rs")),
                ("c", Some("src/a, b.rs")),
                ("d", Some("src/new.rs")),
            ],
        );
        assert_eq!(
            repeated_files(&[&before], &[&after]).as_deref(),
            Some("- src/a, b.rs: thread `b`, thread `c`")
        );
        let (_, findings) = feedback(&[&after], Some(&feedback(&[&before], None).0));
        assert_eq!(findings, 3);
        // Without a title, the heading is the link alone.
        let untitled = |merge_request: MergeRequestRecord| MergeRequestRecord {
            title: None,
            ..merge_request
        };
        assert!(repeated_files(&[&untitled(before)], &[&untitled(after)]).is_some());
    }

    #[test]
    fn flags_neither_another_file_nor_another_merge_request_nor_a_thread_without_a_path() {
        let before = commented(SHOP, &[("a", Some("src/a.rs")), ("g", None)]);
        assert_eq!(
            repeated_files(&[&before], &[&commented(SHOP, &[("b", Some("src/b.rs"))])]),
            None
        );
        assert_eq!(
            repeated_files(&[&before], &[&commented(WEB, &[("b", Some("src/a.rs"))])]),
            None
        );
        assert_eq!(repeated_files(&[&before], &[&commented(SHOP, &[("h", None)])]), None);
    }

    #[test]
    fn flags_a_file_whether_or_not_its_threads_name_a_line() {
        let mut before = commented(SHOP, &[("a", Some("src/a.rs"))]);
        before.threads[0].line = None;
        let after = commented(SHOP, &[("b", Some("src/a.rs"))]);
        assert!(repeated_files(&[&before], &[&after]).is_some());
        assert!(repeated_files(&[&after], &[&before]).is_some());
    }

    #[test]
    fn tells_the_fix_what_to_do_with_the_files_the_feedback_flags() {
        let catalogue = crate::catalogue::tests::shipped_catalogue();
        let instructions = &catalogue["address-threads"].instructions;
        assert!(instructions.contains(REPEATED_FILES_HEADING.trim_end_matches(':')));
        // An acknowledgement keeps its thread pending, and calls for no follow-up nor redesign.
        assert!(instructions.contains("A thread that only accepts the fix"));
    }

    #[test]
    fn counts_no_failed_job_as_a_hit_on_a_file() {
        let mut failing = commented(SHOP, &[]);
        failing.pipeline = Some(PipelineState::Failed);
        failing.failed_jobs = vec![crate::forge::FailedJob {
            name: "src/a.rs".to_owned(),
            url: None,
        }];
        let after = commented(SHOP, &[("b", Some("src/a.rs"))]);
        assert_eq!(repeated_files(&[&failing], &[&after]), None);
    }
}
