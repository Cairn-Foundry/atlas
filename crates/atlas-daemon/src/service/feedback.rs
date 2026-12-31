// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Going back to the open merge requests by itself: an agent whose work is delivered handles what
//! they got back since, and those the master opened without Atlas become tasks he decides about.

use atlas_link::settings::FEEDBACK;
use chrono::Duration;

use crate::brick::Brick;
use crate::clock::parse_iso;
use crate::contract::{
    AgentStatus, DeliveryRef, MessageAction, MessageKind, PipelineState, PlannedStep, ProjectView, TaskAuthor,
    TaskOrigin, TaskState,
};
use crate::error::{Result, refuse};
use crate::forge::{AssignedMergeRequest, ForgeReading, ForgeThread, parse_merge_request_url};
use crate::language::tr;
use crate::store::{AgentRecord, MergeRequestRecord, MessageExtras, TaskNews};
use crate::workflow::looping_review;

use super::merge_requests::open_merge_requests;
use super::tasks::new_content;
use super::{AgentService, Alert, Event};

/// Gathers the feedback, then hands over to the bricks that fix it.
const FEEDBACK_BRICK: &str = "mr-watch";

/// What names each thing a merge request waits for: a failed pipeline by its commit, a thread by
/// its last comment. One that was handed over is not again, whatever became of it.
fn feedback_keys(merge_request: &MergeRequestRecord) -> impl Iterator<Item = String> {
    let is_failed = merge_request.pipeline == Some(PipelineState::Failed);
    let head = merge_request.head_sha.as_deref().unwrap_or_default();
    let pipeline = is_failed.then(|| format!("pipeline {head}"));
    let threads = merge_request
        .pending_threads()
        .map(|thread| format!("thread {} {}", thread.id, thread.last_note_id));
    pipeline.into_iter().chain(threads)
}

/// Whether the last comment is old enough: reviewers, bots included, write several in a row.
fn is_quiet<'a>(
    threads: impl Iterator<Item = &'a ForgeThread>,
    brick: &Brick,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    let last = threads.filter_map(|thread| parse_iso(&thread.last_note_at)).max();
    let quiet = brick.watch.map_or(0, |watch| i64::from(watch.quiet_minutes));
    last.is_none_or(|last| now - last >= Duration::minutes(quiet))
}

/// The steps of a round: the feedback is gathered, fixed and pushed.
fn planned_round(brick: &Brick) -> Vec<PlannedStep> {
    let bricks = std::iter::once(&brick.id).chain(&brick.fixed_by);
    bricks.cloned().map(PlannedStep::from).collect()
}

impl AgentService {
    /// None once the master took it out of service: Atlas then leaves the feedback alone.
    fn feedback_brick(&self) -> Option<Brick> {
        self.brick(FEEDBACK_BRICK)
            .ok()
            .filter(|brick| !brick.is_disabled && looping_review(brick).is_some())
    }

    /// Whether the agent wrote the merge requests it follows and is done with them.
    pub(super) fn is_author_at_rest(&self, agent: &AgentRecord) -> Result<bool> {
        let has_opened = agent
            .steps
            .iter()
            .any(|step| step.output.as_ref().is_some_and(|output| output.contains_key("mrUrl")));
        Ok(agent.archived_at.is_none()
            && agent.status == AgentStatus::Done
            && has_opened
            && !self.is_reviewing_assigned(agent)?)
    }

    /// Whether the master can send the agent back on what this merge request waits for.
    pub(super) fn has_feedback(&self, agent: &AgentRecord, merge_request: &MergeRequestRecord) -> Result<bool> {
        Ok(feedback_keys(merge_request).next().is_some()
            && self.feedback_brick().is_some()
            && self.is_author_at_rest(agent)?)
    }

    /// Remembers what the agent was just handed over.
    pub(super) fn note_handed_over(&self, agent: &AgentRecord) -> Result<()> {
        for merge_request in open_merge_requests(agent) {
            let mut content = self.store().delivery(&agent.id, &merge_request.url)?;
            let count = content.handed_over.len();
            content.handed_over.extend(feedback_keys(merge_request));
            if content.handed_over.len() > count {
                self.store().save_delivery(&agent.id, &merge_request.url, &content)?;
            }
        }
        Ok(())
    }

    /// Sends the author of merge requests back on what they got since its last round, once every
    /// pipeline ended and the reviewers are done writing.
    pub(super) fn answer_new_feedback(&self, agent_id: &str) -> Result<()> {
        let (Some(agent), Some(brick)) = (self.store().get_agent(agent_id)?, self.feedback_brick()) else {
            return Ok(());
        };
        if !self.is_author_at_rest(&agent)? || self.has_live_session(agent_id) {
            return Ok(());
        }
        let open = open_merge_requests(&agent);
        let is_unsettled = |merge_request: &&MergeRequestRecord| {
            merge_request.checked_at.is_none()
                || merge_request.read_error.is_some()
                || merge_request.pipeline == Some(PipelineState::Running)
        };
        if open.iter().any(is_unsettled) {
            return Ok(());
        }
        let mut has_news = false;
        for merge_request in &open {
            let handed_over = self.store().delivery(agent_id, &merge_request.url)?.handed_over;
            has_news |= feedback_keys(merge_request).any(|key| !handed_over.contains(&key));
        }
        let pending = open.iter().flat_map(|merge_request| merge_request.pending_threads());
        if !has_news || !is_quiet(pending, &brick, self.now()) || !self.is_on_for(FEEDBACK, &agent)? {
            return Ok(());
        }
        let rounds = agent.steps.iter().filter(|step| step.brick_id == brick.id);
        let rounds = rounds.filter(|step| step.is_finished()).map(|step| step.pass).max();
        if let (Some(rounds), Some(most)) = (rounds, brick.max_passes)
            && rounds >= most
        {
            return self.hand_feedback_to_master(&agent, rounds);
        }
        if !self.has_quota()? || !self.has_room()? {
            return Ok(());
        }
        self.start_round(&agent, &brick)
    }

    fn start_round(&self, agent: &AgentRecord, brick: &Brick) -> Result<()> {
        let reason = tr!(
            "La MR a des retours : je les traite.",
            "The MR got feedback: I am handling it."
        );
        self.set_workflow(&agent.id, &planned_round(brick), &reason)?;
        self.emit(Event::Deliveries);
        Ok(())
    }

    /// Round after round, feedback still comes: the master is told once of what is new, and decides.
    fn hand_feedback_to_master(&self, agent: &AgentRecord, rounds: u32) -> Result<()> {
        self.note_handed_over(agent)?;
        let reason = tr!(
            "{rounds} séries de retours déjà traitées sur la MR, et il en reste",
            "{rounds} rounds of feedback already handled on the MR, and some is left"
        );
        let text = tr!(
            "{} : {reason}. Que voulez-vous faire ?",
            "{}: {reason}. What do you want to do?",
            agent.ticket_ref
        );
        let alert = Alert::new(
            MessageKind::Hold,
            vec![MessageAction::Deliveries, MessageAction::Session],
        )
        .with_detail(&self.watch_hand_over(agent, &reason));
        self.alert_master(&text, Some(agent), alert)
    }

    /// The master sends the agent back on what its merge requests wait for, whatever was handed
    /// over before.
    pub async fn address_delivery(&self, delivery: &DeliveryRef) -> Result<()> {
        self.require_delivery(delivery)?;
        let agent = self.store().require_agent(&delivery.agent_id)?;
        for merge_request in open_merge_requests(&agent) {
            self.read_merge_request(&agent, merge_request).await?;
        }
        let (agent, merge_request, _) = self.require_delivery(delivery)?;
        let Some(brick) = self.feedback_brick() else {
            refuse!(
                "la brique {FEEDBACK_BRICK} est désactivée",
                "the brick {FEEDBACK_BRICK} is disabled"
            );
        };
        if !self.is_author_at_rest(&agent)? {
            refuse!("un agent travaille encore dessus", "an agent is still working on it");
        }
        if !self.has_feedback(&agent, &merge_request)? {
            refuse!(
                "cette MR n'a plus de retour à traiter",
                "this MR has no feedback left to handle"
            );
        }
        self.start_round(&agent, &brick)?;
        self.advance_watch(&agent.id).await
    }

    /// Proposes a task for each merge request the master opened without Atlas that waits for something.
    pub(super) async fn propose_feedback_tasks(
        &self,
        project: &ProjectView,
        merge_requests: &[AssignedMergeRequest],
    ) -> Result<()> {
        let Some(brick) = self.feedback_brick() else {
            return Ok(());
        };
        if !self.is_on_in(FEEDBACK, Some(&project.path))? {
            return Ok(());
        }
        for merge_request in merge_requests.iter().filter(|candidate| candidate.is_author) {
            let Some(reference) = parse_merge_request_url(&merge_request.url) else {
                continue;
            };
            // An agent on the board that wrote it handles its feedback itself.
            let mut is_followed = false;
            for agent in self.followers(&reference)? {
                is_followed |= !self.is_reviewing(&agent)?;
            }
            if is_followed || !self.is_recent(merge_request) {
                continue;
            }
            match self.0.deps.forge.read(reference).await {
                Ok(reading) => self.propose_feedback_task(project, merge_request, reading, &brick)?,
                Err(error) => tracing::warn!("{}: {error}", merge_request.url),
            }
        }
        Ok(())
    }

    fn propose_feedback_task(
        &self,
        project: &ProjectView,
        merge_request: &AssignedMergeRequest,
        reading: ForgeReading,
        brick: &Brick,
    ) -> Result<()> {
        let is_failed = reading.pipeline == PipelineState::Failed;
        let head_sha = reading.head_sha.clone();
        let read = MergeRequestRecord {
            url: merge_request.url.clone(),
            threads: reading.threads,
            ..MergeRequestRecord::default()
        };
        // A thread where only the master wrote is a note to his reviewers.
        let is_own_note =
            |thread: &&ForgeThread| !thread.notes.is_empty() && thread.notes.iter().all(|note| note.is_viewer);
        let pending: Vec<&ForgeThread> = read.pending_threads().filter(|thread| !is_own_note(thread)).collect();
        let is_running = reading.pipeline == PipelineState::Running;
        if is_running || !is_quiet(pending.iter().copied(), brick, self.now()) {
            return Ok(());
        }
        // The link tells one piece of feedback from the next: a task the master dropped does not come back.
        let url = match pending.iter().max_by_key(|thread| parse_iso(&thread.last_note_at)) {
            Some(thread) => thread.url.clone(),
            None if is_failed => format!("{}#{head_sha}", merge_request.url),
            None => return Ok(()),
        };
        let title = tr!(
            "Traiter les retours de {}",
            "Handle the feedback of {}",
            merge_request.reference
        );
        let is_proposed = self.store().open_tasks()?.iter().any(|task| {
            task.content
                .origins
                .iter()
                .any(|origin| origin.label.as_ref() == Some(&merge_request.label))
        });
        if is_proposed || self.store().has_task_from(&url)? {
            return Ok(());
        }
        // Without the words of the reviewers: the main session reads its tasks.
        let mut waits = Vec::new();
        if is_failed {
            waits.push(tr!("la pipeline est en échec", "the pipeline failed"));
        }
        match pending.len() {
            0 => {}
            1 => waits.push(tr!(
                "un commentaire attend une réponse",
                "one comment waits for an answer"
            )),
            count => waits.push(tr!(
                "{count} commentaires attendent une réponse",
                "{count} comments wait for an answer"
            )),
        }
        let mut content = new_content(
            title,
            TaskOrigin {
                author: TaskAuthor::Orchestrator,
                label: Some(merge_request.label.clone()),
                url: Some(url),
            },
        );
        let waits = waits.join(&tr!(" et ", " and "));
        content.summary = tr!(
            "Sur votre MR {} : {waits}.",
            "On your MR {}: {waits}.",
            merge_request.url
        );
        content.is_explored = true;
        content.is_sorted = true;
        // Told below.
        content.told = Some(TaskNews::Asked);
        let task = self.store().add_task(TaskState::Yours, Some(&project.path), &content)?;
        self.tell_task(&task)?;
        let extras = MessageExtras {
            actions: vec![MessageAction::Tasks],
            ..MessageExtras::default()
        };
        let told = tr!(
            "Votre MR {} a des retours. J'ai mis leur traitement dans les tâches, à vous de décider.",
            "Your MR {} got feedback. I put handling it in the tasks, for you to decide.",
            merge_request.reference
        );
        self.post_message(&told, None, extras)?;
        self.notify(&told)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::iso;
    use crate::contract::{SettingInput, SettingScope};
    use crate::forge::ThreadNote;
    use crate::service::reviews::tests::{MR, assigned, factory};
    use crate::store::TaskRecord;
    use crate::testing::{Env, reading, thread};
    use atlas_link::settings::OFF;

    /// A project whose only open merge request is one the master opened by himself.
    async fn own_merge_request() -> Env {
        let env = factory().await;
        // Long after the comments of the tests.
        env.clock.advance_minutes(60);
        env.forge.set_assigned(vec![AssignedMergeRequest {
            updated_at: iso(env.service.now()),
            is_assignee: false,
            is_author: true,
            ..assigned()
        }]);
        env
    }

    fn commented(id: &str) -> ForgeReading {
        ForgeReading {
            threads: vec![thread(id, id)],
            ..reading()
        }
    }

    async fn look(env: &Env) -> Vec<TaskRecord> {
        env.service.poll_project_merge_requests().await.expect("poll");
        env.store.open_tasks().expect("tasks")
    }

    #[tokio::test]
    async fn proposes_the_feedback_of_a_merge_request_the_master_opened_himself_once() {
        let env = own_merge_request().await;
        assert!(look(&env).await.is_empty(), "nothing to handle yet");
        env.forge.set(MR, Ok(commented("d1")));
        let tasks = look(&env).await;
        assert_eq!(tasks.len(), 1);
        let task = &tasks[0];
        assert_eq!(task.state, TaskState::Yours);
        assert_eq!(task.content.title, "Traiter les retours de shop#7");
        assert!(task.content.summary.contains(MR), "{}", task.content.summary);
        assert!(
            !task.content.summary.contains("Remarque"),
            "the words of others stay out"
        );
        assert_eq!(env.terminals.count(), 0, "the master decides");

        // More of it while the task waits is still the same work.
        env.forge.set(MR, Ok(commented("d2")));
        assert_eq!(look(&env).await.len(), 1);
    }

    #[tokio::test]
    async fn proposes_a_failed_pipeline_and_leaves_alone_what_is_not_over() {
        let env = own_merge_request().await;
        let with = |pipeline| ForgeReading { pipeline, ..reading() };
        env.forge.set(MR, Ok(with(PipelineState::Running)));
        assert!(look(&env).await.is_empty());
        let mut fresh = commented("d1");
        fresh.threads[0].last_note_at = iso(env.service.now());
        env.forge.set(MR, Ok(fresh));
        assert!(look(&env).await.is_empty(), "the reviewer may still be writing");
        // The master alone wrote in it: a note for his reviewers.
        let mut own = commented("d1");
        own.threads[0].notes = vec![ThreadNote {
            id: "d1".to_owned(),
            is_viewer: true,
            is_bot: false,
            is_before_push: false,
        }];
        env.forge.set(MR, Ok(own));
        assert!(look(&env).await.is_empty());
        env.forge.set(MR, Ok(with(PipelineState::Failed)));
        assert!(look(&env).await[0].content.summary.contains("pipeline est en échec"));
    }

    #[tokio::test]
    async fn proposes_nothing_once_turned_off_nor_for_what_the_master_was_only_given() {
        let env = own_merge_request().await;
        env.forge.set(MR, Ok(commented("d1")));
        let input = SettingInput {
            key: FEEDBACK.to_owned(),
            value: Some(OFF.to_owned()),
            scope: SettingScope::Everywhere,
        };
        env.service.set_setting(&input).expect("setting");
        assert!(look(&env).await.is_empty());

        let env = factory().await;
        env.forge.set(MR, Ok(commented("d1")));
        assert!(look(&env).await.is_empty());
        assert_eq!(env.terminals.count(), 1, "it is reviewed, not fixed");
        // Nor does the reviewer go and fix the work of someone else.
        env.service.poll_merge_requests().await.expect("poll");
        let reviewer = env.store.list_agents(false).expect("agents").remove(0);
        env.close_step(&reviewer.id).await;
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.agent(&reviewer.id).steps.len(), 1);
    }
}
