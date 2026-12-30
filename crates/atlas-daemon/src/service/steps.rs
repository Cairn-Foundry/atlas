// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Moving an agent through its workflow: the brief of a step, its completion, the review passes
//! and the changes the orchestrator or the master make to what remains.

use std::collections::HashMap;
use std::time::Duration;

use serde::Deserialize;

use crate::brick::{Brick, BrickApproval, NOTE_SECTION};
use crate::claude::read_activity;
use crate::clock::{elapsed_ms, iso};
use crate::contract::{
    AgentStatus, CardContent, CardKind, MergeRequestState, MessageAction, MessageKind, PlannedStep, StepOutput,
    StepState,
};
use crate::error::{Error, Result, refuse};
use crate::forge::{merge_request_urls, parse_merge_request_url};
use crate::language::tr;
use crate::prompts::{NO_BRANCH_NOTICE, step_brief};
use crate::store::{AgentPatch, AgentRecord, NewStep, StepPatch, StepRecord};
use crate::workflow::{
    LoopingReview, ReviewOutcome, SessionTraits, can_share_session, evaluate_review_pass, looping_review, pass_model,
    workflow_issues,
};

use super::channels::{block_card, cut_at_word};
use super::plan_reviews::require_no_pending_plan;
use super::{AgentService, Alert, ApprovalDecision, Event, SetupRun, blocking};

/// Longest a step that builds waits for an install before it starts anyway.
const SETUP_WAIT: Duration = Duration::from_secs(15 * 60);

/// A field of `complete_step` as an agent hands it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum FieldValue {
    Text(String),
    Number(serde_json::Number),
    List(Vec<String>),
}

/// A field as text: agents often hand a list where a text is asked, which is no reason to refuse the step.
pub(super) fn field_text(value: Option<&FieldValue>) -> String {
    match value {
        None => String::new(),
        Some(FieldValue::Text(text)) => text.trim().to_owned(),
        Some(FieldValue::Number(number)) => number.to_string(),
        Some(FieldValue::List(items)) if items.is_empty() => "none".to_owned(),
        Some(FieldValue::List(items)) => items
            .iter()
            .map(|item| format!("- {item}"))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteStepInput {
    /// The fields the brick asks for, by name; a list is taken as one item per line.
    pub fields: HashMap<String, FieldValue>,
    #[serde(default)]
    pub findings_above_threshold: Option<u32>,
}

/// Fields of a step that hand over the merge requests it opened: the main one, then the others.
const MERGE_REQUEST_FIELDS: [&str; 2] = ["mrUrl", "otherMrs"];

/// The merge requests a closed step says it opened. The main field may be a link of a forge Atlas
/// does not read: it is kept as long as it is a link; in the others only known forges are found.
fn opened_merge_requests(output: &StepOutput) -> Vec<String> {
    let mut urls = Vec::new();
    for field in MERGE_REQUEST_FIELDS {
        let Some(text) = output.get(field) else {
            continue;
        };
        let found = merge_request_urls(text);
        let text = text.trim();
        if found.is_empty()
            && field == MERGE_REQUEST_FIELDS[0]
            && text.starts_with("http")
            && !text.contains(char::is_whitespace)
        {
            urls.push(text.to_owned());
        }
        urls.extend(found.into_iter().filter(|url| !urls.contains(url)).collect::<Vec<_>>());
    }
    urls
}

/// The step that comes right after the step `step_id` in the agent's workflow.
fn step_after<'a>(agent: &'a AgentRecord, step_id: &str) -> Option<&'a StepRecord> {
    let index = agent.steps.iter().position(|step| step.id == step_id)?;
    agent.steps.get(index + 1)
}

pub(super) fn brick_ids(planned: &[PlannedStep]) -> Vec<String> {
    planned.iter().map(|asked| asked.brick.clone()).collect()
}

/// Why an agent stops for the master once a step is closed.
struct Hold {
    /// Short enough for the board.
    reason: String,
    /// What the card says instead of the reason, when there is more to hand over.
    detail: Option<String>,
}

/// Fields that hold the outcome of a work written for the master, the best one first.
const OUTCOME_FIELDS: [&str; 2] = ["report", "result"];
/// How much of an outcome the main thread quotes: the rest is read in the channel.
const QUOTE_MAX_CHARS: usize = 280;

/// What a work that opens no merge request leaves the master to read: its report, else its result,
/// else all its last step handed over.
fn work_report(agent: &AgentRecord) -> Option<String> {
    let outputs = || agent.steps.iter().rev().filter_map(|step| step.output.as_ref());
    let outcome = OUTCOME_FIELDS
        .iter()
        .find_map(|field| outputs().find_map(|output| output.get(*field)));
    if let Some(outcome) = outcome {
        return Some(outcome.clone());
    }
    let fields: Vec<String> = outputs()
        .next()?
        .iter()
        .map(|(name, text)| format!("### {name}\n\n{text}"))
        .collect();
    Some(fields.join("\n\n")).filter(|report| !report.is_empty())
}

/// The first paragraph of a report, on one line: its headings say nothing on their own.
fn first_words(report: &str) -> String {
    let paragraph: Vec<&str> = report
        .lines()
        .map(str::trim)
        .skip_while(|line| line.is_empty() || line.starts_with('#'))
        .take_while(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    cut_at_word(&paragraph.join(" "), QUOTE_MAX_CHARS)
}

/// Whether all the merge requests of an agent, if it has any, are merged.
pub(super) fn has_all_merged(agent: &AgentRecord) -> bool {
    !agent.merge_requests.is_empty()
        && agent
            .merge_requests
            .iter()
            .all(|merge_request| merge_request.state == Some(MergeRequestState::Merged))
}

fn plural(count: u32) -> &'static str {
    if count > 1 { "s" } else { "" }
}

impl AgentService {
    /// The steps to write for `planned`, after those of `history`. The model and effort asked for a
    /// step replace those of its brick. Review passes are numbered after those the agent already ran:
    /// a pass the master asks for once the reviews stopped is the next one, so it rereads only the fix
    /// commits and the cap still holds.
    pub(super) fn plan_steps(&self, history: &[&StepRecord], planned: &[PlannedStep]) -> Result<Vec<NewStep>> {
        let mut last_pass: HashMap<&str, u32> = HashMap::new();
        // A pass under way counts as run: the next one follows it.
        for step in history
            .iter()
            .filter(|step| matches!(step.state, StepState::Done | StepState::Current))
        {
            let pass = last_pass.entry(&step.brick_id).or_default();
            *pass = (*pass).max(step.pass);
        }
        planned
            .iter()
            .map(|asked| {
                let brick = &self.brick(&asked.brick)?;
                let (pass, brick_model) = if looping_review(brick).is_some() {
                    let pass = last_pass.entry(&asked.brick).or_default();
                    *pass += 1;
                    (*pass, pass_model(brick, *pass))
                } else {
                    (1, brick.model.as_str())
                };
                Ok(NewStep {
                    brick_id: asked.brick.clone(),
                    name: brick.name.clone(),
                    model: asked.model.as_deref().unwrap_or(brick_model).to_owned(),
                    effort: asked.effort.or(brick.effort),
                    state: StepState::Upcoming,
                    pass,
                })
            })
            .collect()
    }

    /// The brief of the current step, without the sections of the case file its session already holds.
    pub fn next_step(&self, agent_id: &str) -> Result<String> {
        self.brief_current_step(agent_id, false)
    }

    fn brief_current_step(&self, agent_id: &str, is_full: bool) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        let Some(step) = agent.current_step().filter(|_| agent.status != AgentStatus::Done) else {
            return Ok("The work is delivered: no step left. Answer the master if he asks you a question.".to_owned());
        };
        let brick = &self.step_brick(&agent, step)?;
        let held = if is_full {
            Vec::new()
        } else {
            self.sections_held_by_session(&agent, brick)?
        };
        let mut parts = vec![step_brief(&agent, step, brick, &held)];
        if brick.needs_dependencies {
            parts.extend(self.setup_notices(&agent));
        }
        self.update(
            agent_id,
            AgentPatch {
                stop_blocks: Some(0),
                ..AgentPatch::default()
            },
        )?;
        Ok(parts.join("\n\n"))
    }

    /// The sections of the case file the agent's live session already holds: written there by the
    /// `complete_step` of their own step, or handed there by the brief of a later step that reads
    /// them. Each is the latest finished version, the one the case file would show.
    fn sections_held_by_session(&self, agent: &AgentRecord, brick: &Brick) -> Result<Vec<String>> {
        let Some(session) = agent.live_session_id.as_deref() else {
            return Ok(Vec::new());
        };
        let in_session = |step: &StepRecord| step.session_id.as_deref() == Some(session);
        let mut held = Vec::new();
        for section in brick.reads.iter().filter(|section| *section != NOTE_SECTION) {
            let Some(source) = agent
                .steps
                .iter()
                .rposition(|step| step.brick_id == *section && step.is_finished())
            else {
                continue;
            };
            let mut is_held = in_session(&agent.steps[source]);
            for later in agent.steps[source + 1..]
                .iter()
                .filter(|step| step.is_finished() && in_session(step))
            {
                if is_held {
                    break;
                }
                is_held = self.brick(&later.brick_id)?.reads.contains(section);
            }
            if is_held {
                held.push(section.clone());
            }
        }
        Ok(held)
    }

    /// `next_step` as the agent calls it: a step that builds first waits for the installs Atlas runs in its folders.
    /// `is_full` hands the whole case file, for a session that lost part of it to a compaction.
    pub async fn next_step_when_ready(&self, agent_id: &str, is_full: bool) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        let needs_dependencies = match agent.current_step() {
            Some(step) => self.brick(&step.brick_id)?.needs_dependencies,
            None => false,
        };
        let running: Vec<SetupRun> = self
            .setup_runs(&agent)
            .into_iter()
            .filter(|run| run.result.borrow().is_none())
            .collect();
        if needs_dependencies && !running.is_empty() {
            let all_done = async {
                for mut run in running {
                    // A sender dropped without a result means the install task is gone: nothing left to wait for.
                    let _ = run.result.wait_for(Option::is_some).await;
                }
            };
            let _ = tokio::time::timeout(SETUP_WAIT, all_done).await;
        }
        self.brief_current_step(agent_id, is_full)
    }

    fn read_fields(&self, brick: &Brick, fields: &HashMap<String, FieldValue>) -> Result<StepOutput> {
        let mut output = StepOutput::new();
        let mut missing = Vec::new();
        for (field, _) in brick.expected_fields() {
            let value = field_text(fields.get(field));
            if value.is_empty() {
                missing.push(field);
            } else {
                output.insert(field.to_owned(), value);
            }
        }
        if !missing.is_empty() {
            refuse!(
                "champs manquants dans fields : {}. Une liste vide s'écrit \"none\".",
                "missing fields in fields: {}. An empty list is written \"none\".",
                missing.join(", ")
            );
        }
        Ok(output)
    }

    pub async fn complete_step(&self, agent_id: &str, input: CompleteStepInput) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        self.require_not_delivered(&agent)?;
        require_no_pending_plan(&agent)?;
        if agent.status == AgentStatus::Waiting {
            refuse!(
                "tu as posé une question au maître avec ask_user : attends sa réponse dans ce terminal avant de clore l'étape",
                "you asked the master a question with ask_user: wait for his answer in this terminal before closing the step"
            );
        }
        let step = self.require_current(&agent)?.clone();
        let brick = &self.step_brick(&agent, &step)?;
        let output = self.read_fields(brick, &input.fields)?;
        if brick.requires_clean_tree {
            if agent.branch.is_empty() {
                return Err(Error::refusal(NO_BRANCH_NOTICE));
            }
            let dirty = self.dirty_folders(&agent).await?;
            if !dirty.is_empty() {
                refuse!(
                    "git status n'est pas propre dans {} : commite ton travail (commits atomiques, au format du dépôt) avant de clore l'étape. \
                     Les étapes suivantes lisent des commits. Atlas prime ici sur une règle du dépôt qui interdit de commiter.",
                    "git status is not clean in {}: commit your work (atomic commits, in the format of the repository) before closing the step. \
                     The next steps read commits. Atlas prevails here over a rule of the repository that forbids committing.",
                    dirty.join(", ")
                );
            }
        }
        if brick.answers_threads {
            let unanswered = self.unanswered_threads(&agent);
            if !unanswered.is_empty() {
                refuse!(
                    "threads sans réponse : {}. Réponds à chacun avec reply_to_thread : ce qui est corrigé et dans quel commit, ou pourquoi tu le laisses.",
                    "threads without an answer: {}. Answer each one with reply_to_thread: what is fixed and in which commit, or why you leave it.",
                    unanswered.join(", ")
                );
            }
        }
        let findings = match (looping_review(brick), input.findings_above_threshold) {
            (None, _) => None,
            (Some(_), Some(findings)) => Some(findings),
            (Some(_), None) => {
                refuse!(
                    "indique findingsAboveThreshold : le nombre de findings au seuil trouvés pendant cette passe",
                    "give findingsAboveThreshold: the number of findings at the threshold found during this pass"
                )
            }
        };
        if brick.approval == BrickApproval::Master {
            return self.submit_plan(agent_id, &step.id, output, findings);
        }
        if brick.approval == BrickApproval::Orchestrator
            && let ApprovalDecision::Rejected(reason) = self.request_approval(&agent, &step, &output).await?
        {
            refuse!(
                "l'orchestrateur renvoie l'étape {} : {reason}. Complète-la, puis rappelle complete_step.",
                "the orchestrator sends the step {} back: {reason}. Complete it, then call complete_step again.",
                step.name
            );
        }
        self.close_step(agent_id, &step.id, output, findings).await
    }

    /// The master closes a step that addresses MR feedback without waiting for the agent: the
    /// feedback is already dealt with. The live session ends first so the agent stops working, then
    /// the step closes without the checks of `complete_step` (threads answered, clean tree).
    pub async fn skip_step(&self, agent_id: &str) -> Result<()> {
        let agent = self.store().require_agent(agent_id)?;
        self.require_not_delivered(&agent)?;
        require_no_pending_plan(&agent)?;
        let step = self.require_current(&agent)?.clone();
        let brick = &self.brick(&step.brick_id)?;
        if !brick.answers_threads {
            refuse!(
                "l'étape {} ne traite pas de retours de MR : seule une étape de retours peut être forcée",
                "the step {} does not address MR feedback: only a feedback step can be forced",
                step.name
            );
        }
        self.close_session(agent_id, "step forced by the master", Duration::ZERO)?;
        // The threads the master waves through count as closed without an answer, as when the agent
        // closes them silently: left open, the next watch pass would hand them over again.
        let unanswered = self.unanswered_threads(&agent);
        for merge_request in &agent.merge_requests {
            for thread in merge_request
                .threads
                .iter()
                .filter(|thread| unanswered.contains(&thread.id))
            {
                self.store()
                    .record_answer(agent_id, &merge_request.url, &thread.id, &thread.last_note_id, true)?;
            }
        }
        let output = brick
            .expected_fields()
            .into_iter()
            .map(|(field, _)| (field.to_owned(), "none (step forced by the master)".to_owned()))
            .collect();
        self.close_step(agent_id, &step.id, output, None).await.map(drop)
    }

    /// Records what the current step produced and cost, then moves the agent on.
    pub(super) async fn close_step(
        &self,
        agent_id: &str,
        step_id: &str,
        output: StepOutput,
        findings: Option<u32>,
    ) -> Result<String> {
        let find_step = |agent: &AgentRecord| agent.steps.iter().find(|candidate| candidate.id == step_id).cloned();
        let unknown_step = || Error::internal(tr!("étape inconnue : {step_id}", "unknown step: {step_id}"));
        let asked = self.store().require_agent(agent_id)?;
        let session = find_step(&asked).ok_or_else(unknown_step)?;
        let ended_at = iso(self.now());
        let (worktree, claude_dir, until) = (asked.worktree_path, self.0.deps.claude_dir.clone(), ended_at.clone());
        // The transcripts of a long session weigh tens of megabytes: read off the runtime thread.
        let (head_sha, activity) = blocking(move || {
            let activity = match (&session.session_id, &session.started_at) {
                (Some(session_id), Some(started_at)) => read_activity(&claude_dir, session_id, started_at, &until),
                _ => None,
            };
            (foundry_git::head_commit(&worktree), activity)
        })
        .await?;
        // Nothing awaits from here on: of two calls for the same step, the second finds it closed.
        let before = self.store().require_agent(agent_id)?;
        let step = find_step(&before).ok_or_else(unknown_step)?;
        if step.state != StepState::Current {
            refuse!(
                "l'étape {} est déjà close : appelle next_step pour la suivante",
                "the step {} is already closed: call next_step for the next one",
                step.name
            );
        }
        // Every brick the move needs is found before the first write: one the master deleted
        // meanwhile refuses the call instead of leaving the agent between two steps.
        let brick = &self.brick(&step.brick_id)?;
        for later in before.upcoming_steps() {
            self.brick(&later.brick_id)?;
        }
        let opened_mrs = opened_merge_requests(&output);
        self.store().update_step(
            &step.id,
            StepPatch {
                state: Some(StepState::Done),
                ended_at: Some(Some(ended_at)),
                // A step closed while the agent is still shown waiting counts that wait too.
                wait_ms: Some(
                    before.step_wait_ms
                        + before
                            .waiting_since
                            .as_deref()
                            .map_or(0, |since| elapsed_ms(since, self.now())),
                ),
                output: Some(Some(output)),
                findings: Some(findings),
                head_sha: Some(head_sha),
                usage: Some(activity.map(|activity| activity.usage)),
                tool_calls: Some(activity.map(|activity| activity.tool_calls)),
                ..StepPatch::default()
            },
        )?;
        let added = self.store().add_merge_requests(agent_id, &opened_mrs)?;
        if !added.is_empty() {
            let text = match added.len() {
                1 => tr!("{} a ouvert sa MR.", "{} opened its MR.", before.ticket_ref),
                count => tr!("{} a ouvert {count} MRs.", "{} opened {count} MRs.", before.ticket_ref),
            };
            self.post_merge_request_card(&before, added, &text)?;
        }
        self.add_followers(agent_id, &step)?;

        let hold = match (looping_review(brick), findings) {
            (Some(review), Some(findings)) => self.apply_review_outcome(agent_id, &step, brick, review, findings)?,
            _ => None,
        };
        self.enter_next_step(agent_id, &step, hold)
    }

    /// Adds after a closed step the bricks in service that follow its brick, unless the workflow
    /// already goes on with them. A brick that watches merge requests only follows work that has
    /// one Atlas can read.
    fn add_followers(&self, agent_id: &str, closed: &StepRecord) -> Result<()> {
        let catalogue = self.catalogue();
        let followers: Vec<&Brick> = catalogue
            .values()
            .filter(|brick| !brick.is_disabled && brick.follows.contains(&closed.brick_id))
            .collect();
        let mut after = closed.id.clone();
        for follower in followers {
            let agent = self.store().require_agent(agent_id)?;
            let has_readable_mr = agent
                .merge_requests
                .iter()
                .any(|merge_request| parse_merge_request_url(&merge_request.url).is_some());
            if follower.watch.is_some() && !has_readable_mr {
                continue;
            }
            if let Some(next) = step_after(&agent, &after)
                .filter(|next| next.state == StepState::Upcoming && next.brick_id == follower.id)
            {
                after = next.id.clone();
                continue;
            }
            let history: Vec<&StepRecord> = agent.steps.iter().collect();
            for step in self.plan_steps(&history, &[follower.id.clone().into()])? {
                self.store().insert_step_after(agent_id, &after, &step)?;
            }
            if let Some(inserted) = step_after(&self.store().require_agent(agent_id)?, &after) {
                after = inserted.id.clone();
            }
        }
        Ok(())
    }

    /// Shapes the steps that follow a finished review pass. Returns why the agent must stop for the
    /// master, none when it carries on. A watch out of passes still gets one more planned, behind the
    /// hold: resuming the agent runs exactly that one.
    fn apply_review_outcome(
        &self,
        agent_id: &str,
        step: &StepRecord,
        brick: &Brick,
        review: LoopingReview<'_>,
        findings: u32,
    ) -> Result<Option<Hold>> {
        let agent = self.store().require_agent(agent_id)?;
        let upcoming: Vec<&StepRecord> = agent.upcoming_steps().collect();
        // The fix the workflow already plans: the next steps, as long as they follow fixedBy in order.
        let planned_fix = upcoming
            .iter()
            .zip(review.fixed_by)
            .take_while(|(next, fix)| next.brick_id == **fix)
            .count();
        let is_fix_planned = planned_fix > 0;
        let mut is_needed_later = false;
        for later in upcoming
            .iter()
            .filter(|later| !review.fixed_by.contains(&later.brick_id))
        {
            is_needed_later |= &self.brick(&later.brick_id)?.requires.contains(&brick.id);
        }
        let skipped = || StepPatch {
            state: Some(StepState::Skipped),
            ..StepPatch::default()
        };
        match evaluate_review_pass(
            review,
            step.pass,
            findings,
            is_fix_planned || step.pass > 1 || is_needed_later,
        ) {
            ReviewOutcome::Converged => {
                if !is_fix_planned {
                    return Ok(None);
                }
                for planned in &upcoming[..planned_fix] {
                    self.store().update_step(&planned.id, skipped())?;
                }
                // The pass planned to reread the correction would reread the same commits.
                if let Some(recheck) = upcoming.get(planned_fix).filter(|recheck| recheck.brick_id == brick.id) {
                    self.store().update_step(&recheck.id, skipped())?;
                }
                Ok(None)
            }
            ReviewOutcome::ReportOnly => Ok(None),
            ReviewOutcome::FixAndReview => {
                self.plan_fix_and_next_pass(agent_id, step, brick, review, &upcoming[..planned_fix])?;
                Ok(None)
            }
            ReviewOutcome::Exhausted if review.is_watch => {
                self.plan_fix_and_next_pass(agent_id, step, brick, review, &upcoming[..planned_fix])?;
                let reason = tr!(
                    "{} passes sur les retours des MRs sans converger : il en reste {findings}",
                    "{} passes on the feedback of the MRs without converging: {findings} left",
                    step.pass
                );
                let detail = Some(self.watch_hand_over(&self.store().require_agent(agent_id)?, &reason));
                Ok(Some(Hold { reason, detail }))
            }
            ReviewOutcome::Exhausted => Ok(Some(Hold {
                reason: tr!(
                    "{} passes de review sans converger : il reste {findings} finding{} au seuil",
                    "{} review passes without converging: {findings} finding{} left at the threshold",
                    step.pass,
                    plural(findings)
                ),
                detail: None,
            })),
        }
    }

    /// Gives the fix the bricks it lacks after `planned_fix`, then the numbered next pass.
    fn plan_fix_and_next_pass(
        &self,
        agent_id: &str,
        step: &StepRecord,
        brick: &Brick,
        review: LoopingReview<'_>,
        planned_fix: &[&StepRecord],
    ) -> Result<()> {
        // The fix gets the bricks it lacks, in order, right after what is already planned.
        let mut last_fix_id = planned_fix
            .last()
            .map_or_else(|| step.id.clone(), |planned| planned.id.clone());
        let missing: Vec<PlannedStep> = review.fixed_by[planned_fix.len()..]
            .iter()
            .cloned()
            .map(PlannedStep::from)
            .collect();
        for fix in self.plan_steps(&[], &missing)? {
            self.store().insert_step_after(agent_id, &last_fix_id, &fix)?;
            let refreshed = self.store().require_agent(agent_id)?;
            if let Some(inserted) = step_after(&refreshed, &last_fix_id) {
                last_fix_id = inserted.id.clone();
            }
        }
        let refreshed = self.store().require_agent(agent_id)?;
        // A recheck already planned after the fix gives way to the numbered next pass, which
        // takes over its model and effort: kept, both would reread the same commits.
        let recheck = step_after(&refreshed, &last_fix_id)
            .filter(|recheck| recheck.state == StepState::Upcoming && recheck.brick_id == step.brick_id);
        if let Some(recheck) = recheck {
            self.store().update_step(
                &recheck.id,
                StepPatch {
                    state: Some(StepState::Skipped),
                    ..StepPatch::default()
                },
            )?;
        }
        let pass = step.pass + 1;
        let (model, effort) = recheck.map_or_else(
            || (pass_model(brick, pass), brick.effort),
            |recheck| (recheck.model.as_str(), recheck.effort),
        );
        let next_pass = NewStep {
            brick_id: step.brick_id.clone(),
            name: step.name.clone(),
            model: model.to_owned(),
            effort,
            state: StepState::Upcoming,
            pass,
        };
        self.store().insert_step_after(agent_id, &last_fix_id, &next_pass)?;
        Ok(())
    }

    /// What an agent entering a step starts from: clocks reset, flags of the previous step cleared.
    fn step_start_patch(started_at: &str) -> AgentPatch {
        AgentPatch {
            step_started_at: Some(started_at.to_owned()),
            step_wait_ms: Some(0),
            waiting_since: Some(None),
            threshold_alerted: Some(false),
            stop_blocks: Some(0),
            status: Some(AgentStatus::Working),
            status_reason: Some(None),
            ..AgentPatch::default()
        }
    }

    /// Moves the agent to its next step. The live session carries on when the next brick shares it;
    /// otherwise it closes and the next step opens its own. With `hold` the agent stops before the
    /// next step and the master is asked.
    fn enter_next_step(&self, agent_id: &str, closed: &StepRecord, hold: Option<Hold>) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        let started_at = iso(self.now());
        let start = Self::step_start_patch(&started_at);
        let close_delay = self.0.deps.close_delay;

        let Some(next) = agent.upcoming_steps().next() else {
            self.close_session(agent_id, "work delivered", close_delay)?;
            let done = self.update(
                agent_id,
                AgentPatch {
                    status: Some(AgentStatus::Done),
                    ..start
                },
            )?;
            // A merge request the agent was given to read is not one it opened.
            let has_opened_mr = agent
                .steps
                .iter()
                .any(|step| step.output.as_ref().is_some_and(|output| output.contains_key("mrUrl")));
            if !has_opened_mr && self.is_reviewing(&done)? {
                self.emit(Event::Deliveries);
                let text = tr!(
                    "{} est relue, le rapport est dans Livraison.",
                    "{} is reviewed, the report is under Deliveries.",
                    agent.ticket_ref
                );
                let mut alert = Alert::new(MessageKind::Delivered, vec![MessageAction::Deliveries]);
                alert.merge_requests = done
                    .merge_requests
                    .iter()
                    .map(|reviewed| reviewed.url.clone())
                    .collect();
                if !self.is_reviewing_assigned(&done)? {
                    self.tell_main_thread(
                        &done,
                        &tr!(
                            "**{}** : j'ai tout relu, mon rapport vous attend dans Livraison.",
                            "**{}**: I read it all, my report waits for you under Deliveries.",
                            done.title
                        ),
                    )?;
                }
                self.alert_master(&text, Some(&done), alert)?;
                return Ok("Report filed. This session is about to close.".to_owned());
            }
            let is_merged = has_opened_mr && has_all_merged(&done);
            let what = if is_merged {
                tr!(
                    "Le travail de {} est mergé",
                    "The work of {} is merged",
                    agent.ticket_ref
                )
            } else if has_opened_mr {
                tr!("La MR de {} est ouverte", "The MR of {} is open", agent.ticket_ref)
            } else {
                tr!("{} est terminé", "{} is done", agent.ticket_ref)
            };
            let open = match done.merge_requests.as_slice() {
                [only] => MessageAction::Link {
                    label: tr!("Ouvrir la MR", "Open the MR"),
                    url: only.url.clone(),
                },
                _ => MessageAction::Session,
            };
            let hold_reason = hold.map(|hold| hold.reason);
            let text = match &hold_reason {
                Some(reason) => tr!("{what}, mais {reason}.", "{what}, but {reason}."),
                None if is_merged => format!("{what}."),
                None => tr!("{what} et attend votre relecture.", "{what} and waits for your review."),
            };
            let opened = if has_opened_mr {
                done.merge_requests.iter().map(|opened| opened.url.clone()).collect()
            } else {
                Vec::new()
            };
            let mut alert = Alert::new(MessageKind::Delivered, vec![open, MessageAction::Archive]);
            alert.merge_requests = opened;
            if !has_opened_mr {
                alert.report = work_report(&done);
                alert.suggestions = vec![
                    tr!("Que faire ensuite ?", "What comes next?"),
                    tr!("Note les suites en tâches", "Write the follow-ups down as tasks"),
                ];
            }
            let ending = match (&hold_reason, &alert.report) {
                (Some(reason), _) => tr!(
                    "c'est fait, mais {reason}. Dites-moi comment vous voulez avancer.",
                    "it is done, but {reason}. Tell me how you want to go on."
                ),
                (None, _) if is_merged => tr!("c'est mergé, le sujet est bouclé.", "merged, the subject is closed."),
                (None, _) if has_opened_mr => tr!(
                    "c'est prêt, la MR est ouverte. Je surveille la pipeline et les retours, il ne manque que votre relecture.",
                    "it is ready, the MR is open. I watch the pipeline and the feedback, only your review is missing."
                ),
                (None, Some(report)) => tr!("c'est fait. {}", "it is done. {}", first_words(report)),
                (None, None) => tr!("c'est fait.", "it is done."),
            };
            self.tell_main_thread(&done, &tr!("**{}** : {ending}", "**{}**: {ending}", done.title))?;
            alert.detail = hold_reason;
            self.alert_master(&text, Some(&done), alert)?;
            return Ok("Work delivered. This session is about to close; its id is kept for a resume.".to_owned());
        };

        self.store().update_step(
            &next.id,
            StepPatch {
                state: Some(StepState::Current),
                started_at: Some(Some(started_at.clone())),
                ..StepPatch::default()
            },
        )?;
        let on_next_step = AgentPatch {
            step_id: Some(next.brick_id.clone()),
            ..start
        };
        if let Some(Hold { reason, detail }) = hold {
            self.close_session(agent_id, &format!("held before {}", next.brick_id), close_delay)?;
            self.update(
                agent_id,
                AgentPatch {
                    status: Some(AgentStatus::Blocked),
                    status_reason: Some(Some(reason.clone())),
                    // The hold is a wait for the master, not time spent on the step.
                    waiting_since: Some(Some(started_at)),
                    ..on_next_step
                },
            )?;
            let text = tr!(
                "{} : {reason}. Que voulez-vous faire ?",
                "{}: {reason}. What do you want to do?",
                agent.ticket_ref
            );
            let alert = Alert::new(MessageKind::Hold, vec![MessageAction::Session])
                .with_detail(detail.as_deref().unwrap_or(&reason))
                .with_card(
                    CardKind::Block,
                    block_card(&agent, detail.as_deref().unwrap_or(&reason)),
                );
            self.alert_master(&text, Some(&agent), alert)?;
            return Ok(
                "Step closed. The master is told and will decide what comes next: this session is about to close, end without any other action.".to_owned()
            );
        }

        let next_brick = &self.brick(&next.brick_id)?;
        let shared = self.live(agent_id).filter(|live| {
            let session = SessionTraits {
                group: &live.group,
                model: &live.model,
                effort: live.effort,
                cache_ttl: live.cache_ttl,
                skills: &live.skills,
                subagent_types: &live.subagent_types,
            };
            can_share_session(session, next_brick, &next.model, next.effort)
        });
        self.update(agent_id, on_next_step)?;
        if let Some(live) = shared {
            self.store().update_step(
                &next.id,
                StepPatch {
                    session_id: Some(Some(live.session_id.clone())),
                    ..StepPatch::default()
                },
            )?;
            // The next step's brief comes with the reply: one call and one turn less than asking for it.
            return Ok(format!(
                "Step {} closed. Go straight on to the next one, in this session.\n\n{}",
                closed.name,
                self.next_step(agent_id)?
            ));
        }
        self.move_to_new_session(agent_id, &format!("step {} done", closed.brick_id))?;
        if next_brick.watch.is_some() {
            return Ok(format!(
                "Step {} closed. Atlas now watches the merge requests itself: this session is about to close, end without any other action.",
                closed.name
            ));
        }
        Ok(format!(
            "Step {} closed. The step {} goes to another session: this one is about to close, end without any other action.",
            closed.name, next.name
        ))
    }

    /// Replaces the steps the agent has not started with `planned`. A current step that has no
    /// session yet (the agent was held before it) counts as not started. Steps that disappear stay
    /// in the history as skipped. Returns true when a new current step needs its session opened.
    pub(super) fn replace_upcoming(&self, agent_id: &str, planned: &[PlannedStep]) -> Result<bool> {
        let agent = self.store().require_agent(agent_id)?;
        let current = agent.current_step();
        let is_current_started =
            current.is_some_and(|step| step.session_id.is_some() || self.has_live_session(agent_id));
        let is_current = |step: &StepRecord| current.is_some_and(|current| current.id == step.id);
        let kept: Vec<&StepRecord> = agent
            .steps
            .iter()
            .filter(|step| step.is_finished() || (is_current(step) && is_current_started))
            .collect();
        let kept_ids: Vec<String> = kept.iter().map(|step| step.brick_id.clone()).collect();
        let issues = workflow_issues(&self.catalogue(), &brick_ids(planned), &kept_ids);
        if !issues.is_empty() {
            refuse!("parcours refusé : {}", "workflow refused: {}", issues.join(" ; "));
        }
        let mut remaining: Vec<&str> = planned.iter().map(|asked| asked.brick.as_str()).collect();
        let dropped: Vec<NewStep> = agent
            .steps
            .iter()
            .filter(|step| step.state == StepState::Upcoming || (is_current(step) && !is_current_started))
            .filter(
                |step| match remaining.iter().position(|brick_id| *brick_id == step.brick_id) {
                    Some(index) => {
                        remaining.remove(index);
                        false
                    }
                    None => true,
                },
            )
            .map(|step| NewStep {
                brick_id: step.brick_id.clone(),
                name: step.name.clone(),
                model: step.model.clone(),
                effort: step.effort,
                state: StepState::Skipped,
                pass: step.pass,
            })
            .collect();
        // Built before the first write: a brick gone meanwhile refuses the change, not half of it.
        let upcoming = self.plan_steps(&kept, planned)?;
        if let Some(current) = current.filter(|_| !is_current_started) {
            self.store().update_step(
                &current.id,
                StepPatch {
                    state: Some(StepState::Upcoming),
                    ..StepPatch::default()
                },
            )?;
        }
        self.store().replace_upcoming_steps(agent_id, &dropped, &upcoming)?;
        if is_current_started {
            return Ok(false);
        }

        let refreshed = self.store().require_agent(agent_id)?;
        let Some(first) = refreshed.upcoming_steps().next() else {
            if agent.status != AgentStatus::Done {
                self.update(
                    agent_id,
                    AgentPatch {
                        status: Some(AgentStatus::Done),
                        status_reason: Some(None),
                        ..AgentPatch::default()
                    },
                )?;
            }
            return Ok(false);
        };
        let started_at = iso(self.now());
        self.store().update_step(
            &first.id,
            StepPatch {
                state: Some(StepState::Current),
                started_at: Some(Some(started_at.clone())),
                ..StepPatch::default()
            },
        )?;
        self.update(
            agent_id,
            AgentPatch {
                step_id: Some(first.brick_id.clone()),
                ..Self::step_start_patch(&started_at)
            },
        )?;
        Ok(true)
    }

    /// The orchestrator or the master changes what remains of an agent's workflow.
    pub fn set_workflow(&self, agent_id: &str, planned: &[PlannedStep], reason: &str) -> Result<AgentRecord> {
        let needs_session = self.replace_upcoming(agent_id, planned)?;
        self.post_card(MessageKind::Workflow, &self.store().require_agent(agent_id)?, reason)?;
        if needs_session && !self.has_live_session(agent_id) {
            return self.open_step_session_or_block(agent_id, false, None);
        }
        // A delivered agent reopened to talk: the new step needs its own session, model and brief.
        if needs_session {
            self.move_to_new_session(agent_id, "the workflow changed")?;
        }
        self.update(agent_id, AgentPatch::default())
    }

    /// An agent asks the master something: the card holds the question with its options.
    pub fn ask_user(&self, agent_id: &str, question: impl Into<CardContent>) -> Result<String> {
        let question = question.into();
        let agent = self.store().require_agent(agent_id)?;
        self.require_current(&agent)?;
        self.update(
            agent_id,
            AgentPatch {
                status: Some(AgentStatus::Waiting),
                status_reason: Some(Some(question.title.clone())),
                waiting_since: Some(Some(agent.waiting_since.clone().unwrap_or_else(|| iso(self.now())))),
                stop_blocks: Some(0),
                ..AgentPatch::default()
            },
        )?;
        let text = tr!(
            "L'agent qui travaille sur {} a besoin de votre aide.",
            "The agent working on {} needs your help.",
            agent.ticket_ref
        );
        self.alert_master(
            &text,
            Some(&agent),
            Alert::new(MessageKind::Question, vec![MessageAction::Session]).with_card(CardKind::Question, question),
        )?;
        Ok([
            "The master sees your question on a card, exactly as you passed it: do not write it again.",
            "End your turn and wait, his answer arrives here.",
            "Do nothing that depends on his answer and do not call complete_step before he has answered.",
        ]
        .join(" "))
    }

    pub fn block(&self, agent_id: &str, reason: &str) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        self.require_not_delivered(&agent)?;
        self.withdraw_plan(agent_id)?;
        self.update(
            agent_id,
            AgentPatch {
                status: Some(AgentStatus::Blocked),
                status_reason: Some(Some(reason.to_owned())),
                waiting_since: Some(Some(agent.waiting_since.clone().unwrap_or_else(|| iso(self.now())))),
                stop_blocks: Some(0),
                ..AgentPatch::default()
            },
        )?;
        let text = tr!(
            "L'agent qui travaille sur {} est bloqué et a besoin de votre aide.",
            "The agent working on {} is blocked and needs your help.",
            agent.ticket_ref
        );
        self.alert_master(
            &text,
            Some(&agent),
            Alert::new(MessageKind::Blocked, vec![MessageAction::Session])
                .with_card(CardKind::Block, block_card(&agent, reason)),
        )?;
        Ok("The master sees your reason on a card, exactly as you passed it. End your turn and wait, his answer arrives here.".to_owned())
    }

    /// Gives up the current step and sends the agent on with `planned`, in a fresh session: the
    /// master wants it to ship now, or to go back to a correction. The given-up step stays in the
    /// history as skipped.
    pub fn jump_to(&self, agent_id: &str, planned: &[PlannedStep], reason: &str) -> Result<AgentRecord> {
        let agent = self.store().require_agent(agent_id)?;
        if self.has_pending_approval(agent_id) {
            refuse!(
                "une étape de cet agent attend ta validation : décide d'abord avec approve_step",
                "a step of this agent waits for your validation: decide first with approve_step"
            );
        }
        let finished: Vec<String> = agent
            .steps
            .iter()
            .filter(|step| step.is_finished())
            .map(|step| step.brick_id.clone())
            .collect();
        let issues = workflow_issues(&self.catalogue(), &brick_ids(planned), &finished);
        if !issues.is_empty() {
            refuse!("parcours refusé : {}", "workflow refused: {}", issues.join(" ; "));
        }
        // Every brick is found before the session closes: one gone meanwhile refuses the jump
        // instead of leaving the agent at work with no step.
        self.plan_steps(&[], planned)?;
        self.close_session(agent_id, "moved on by the orchestrator", Duration::ZERO)?;
        if let Some(current) = agent.current_step() {
            self.store().update_step(
                &current.id,
                StepPatch {
                    state: Some(StepState::Skipped),
                    ended_at: Some(Some(iso(self.now()))),
                    ..StepPatch::default()
                },
            )?;
        }
        let needs_session = self.replace_upcoming(agent_id, planned)?;
        self.post_card(MessageKind::Workflow, &self.store().require_agent(agent_id)?, reason)?;
        if needs_session {
            self.open_step_session_or_block(agent_id, false, None)
        } else {
            self.update(agent_id, AgentPatch::default())
        }
    }
}
