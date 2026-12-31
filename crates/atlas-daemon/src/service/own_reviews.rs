// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The review of the merge requests the agents opened, kept about their last commit: an agent asked
//! for a change in its channel pushes it outside of its workflow, and nothing else would read it.

use crate::contract::{AgentStatus, DeliveryRef, FindingsState, PlannedStep, StepState};
use crate::error::{Result, refuse};
use crate::language::tr;
use crate::report::read_findings;
use crate::store::{AgentRecord, DeliveryContent, MergeRequestRecord, SettledCommit, StepRecord};

use super::deliveries::{blocker, decide, last_written, risk_of};
use super::merge_requests::open_merge_requests;
use super::{AgentService, Event};

const REVIEW_BRICK: &str = "review";
const CORRECTION_BRICK: &str = "correction";
const SHIP_BRICK: &str = "ship";

fn last_done(agent: &AgentRecord) -> Option<&StepRecord> {
    agent.steps.iter().rev().find(|step| step.state == StepState::Done)
}

fn has_review(agent: &AgentRecord) -> bool {
    let mut steps = agent.steps.iter();
    steps.any(|step| step.brick_id == REVIEW_BRICK && step.state == StepState::Done && step.findings.is_some())
}

/// Whether the agent fixed the findings of its last review and no review read the fixes since.
pub(super) fn has_unread_fixes(agent: &AgentRecord) -> bool {
    let mut done = agent.steps.iter().rev().filter(|step| step.state == StepState::Done);
    let last = done.find(|step| step.brick_id == CORRECTION_BRICK || step.brick_id == REVIEW_BRICK);
    has_review(agent) && last.is_some_and(|step| step.brick_id == CORRECTION_BRICK)
}

/// Whether something was pushed on the merge request since the last step of an agent that had its
/// work reviewed.
pub(super) fn is_review_outdated(
    agent: &AgentRecord,
    merge_request: &MergeRequestRecord,
    content: &DeliveryContent,
) -> bool {
    let (Some(last), Some(head)) = (last_done(agent), &merge_request.head_sha) else {
        return false;
    };
    let settled = content.settled.as_ref();
    if has_unread_fixes(agent) {
        // Until the forge is read again, the commit it gave is the one from before the fixes.
        return merge_request.checked_at > last.ended_at && settled.is_none_or(|settled| settled.sha != *head);
    }
    has_review(agent) && settled.is_some_and(|settled| settled.step_id == last.id && settled.sha != *head)
}

impl AgentService {
    /// Remembers the commit the last step of the agent left on each of its merge requests. What the
    /// forge said before that step ended is about an older one: when the agent is about to go back
    /// to work, the commit of its folder stands for it.
    pub(super) fn note_settled_commits(&self, agent: &AgentRecord, is_leaving: bool) -> Result<()> {
        // Fixes no review read leave the commit of the last review as the one that was read.
        let Some(last) = last_done(agent).filter(|_| has_review(agent) && !has_unread_fixes(agent)) else {
            return Ok(());
        };
        let open = open_merge_requests(agent);
        for merge_request in &open {
            let content = self.store().delivery(&agent.id, &merge_request.url)?;
            let is_known = content.settled.as_ref().is_some_and(|known| known.step_id == last.id);
            if is_known || content.assignment.is_some() {
                continue;
            }
            let sha = if merge_request.checked_at >= last.ended_at {
                merge_request.head_sha.clone()
            } else {
                // One folder says nothing of the merge requests of the other repositories.
                last.head_sha.clone().filter(|_| is_leaving && open.len() == 1)
            };
            if let Some(sha) = sha {
                let settled = Some(SettledCommit {
                    step_id: last.id.clone(),
                    sha,
                });
                let content = DeliveryContent { settled, ..content };
                self.store().save_delivery(&agent.id, &merge_request.url, &content)?;
            }
        }
        Ok(())
    }

    /// Has an agent review its work again once what it pushed since holds: its pipeline passed, and
    /// nobody waits for an answer on it.
    pub(super) fn renew_own_review(&self, agent: &AgentRecord) -> Result<()> {
        if !self.is_author_at_rest(agent)? {
            return Ok(());
        }
        self.note_settled_commits(agent, false)?;
        for merge_request in open_merge_requests(agent) {
            let content = self.store().delivery(&agent.id, &merge_request.url)?;
            let is_held = blocker(merge_request, risk_of(agent, merge_request, &content)).is_some();
            if is_held || !is_review_outdated(agent, merge_request, &content) || !self.may_review()? {
                continue;
            }
            if let Err(error) = self.review_own_again(agent) {
                tracing::warn!("{} : {error}", merge_request.url);
            }
            // One review reads all the repositories of the agent.
            break;
        }
        Ok(())
    }

    /// The steps of these bricks, none when the user took one of them out of service.
    fn planned_round(&self, bricks: &[&str]) -> Option<Vec<PlannedStep>> {
        let is_on = |id: &&str| self.brick(id).is_ok_and(|brick| !brick.is_disabled);
        let steps = bricks.iter().map(|id| PlannedStep::from((*id).to_owned()));
        bricks.iter().all(is_on).then(|| steps.collect())
    }

    fn start_own_round(&self, agent: &AgentRecord, bricks: &[&str], reason: &str) -> Result<()> {
        let Some(planned) = self.planned_round(bricks) else {
            refuse!(
                "une brique nécessaire est désactivée : {}",
                "a brick this needs is disabled: {}",
                bricks.join(", ")
            );
        };
        self.set_workflow(&agent.id, &planned, reason)?;
        self.emit(Event::Deliveries);
        Ok(())
    }

    /// Ends on a ship: what the review has fixed must reach the merge request.
    pub(super) fn review_own_again(&self, agent: &AgentRecord) -> Result<()> {
        let reason = tr!(
            "La MR a changé depuis ma dernière review : je relis ce qui est nouveau.",
            "The MR changed since my last review: I am reading what is new."
        );
        self.start_own_round(agent, &[REVIEW_BRICK, SHIP_BRICK], &reason)
    }

    /// What the findings of a merge request are worth now, and what can be done with them.
    pub(super) fn findings_state(
        &self,
        agent: &AgentRecord,
        merge_request: &MergeRequestRecord,
    ) -> Result<FindingsState> {
        let content = self.store().delivery(&agent.id, &merge_request.url)?;
        let is_planned = |step: &StepRecord| {
            [REVIEW_BRICK, super::reviews::REVIEW_BRICK].contains(&step.brick_id.as_str())
                && matches!(step.state, StepState::Current | StepState::Upcoming)
        };
        if agent.steps.iter().any(is_planned) {
            return Ok(FindingsState::Renewing);
        }
        if content.assignment.is_some() || !has_review(agent) {
            return Ok(FindingsState::Current);
        }
        let is_unread = has_unread_fixes(agent)
            && agent.current_step().is_none()
            && last_done(agent).is_some_and(|last| merge_request.checked_at <= last.ended_at);
        if is_unread || is_review_outdated(agent, merge_request, &content) {
            return Ok(FindingsState::Outdated);
        }
        let has_findings = last_written(agent, "findings")
            .and_then(read_findings)
            .is_some_and(|findings| !findings.is_empty());
        let can_fix = has_findings
            && self.is_author_at_rest(agent)?
            && self
                .planned_round(&[CORRECTION_BRICK, REVIEW_BRICK, SHIP_BRICK])
                .is_some();
        Ok(if can_fix {
            FindingsState::Fixable
        } else {
            FindingsState::Current
        })
    }

    /// The user has the agent fix what its review left open and push it. The review of the fixes
    /// is `renew_own_review`, once they are on the forge and their pipeline passed.
    pub fn fix_findings(&self, delivery: &DeliveryRef) -> Result<()> {
        let (agent, merge_request, _) = self.require_delivery(delivery)?;
        if agent.status == AgentStatus::Working {
            refuse!("un agent travaille encore dessus", "an agent is still working on it");
        }
        if self.findings_state(&agent, &merge_request)? != FindingsState::Fixable {
            refuse!(
                "cette MR n'a pas de retour de review à corriger",
                "this MR has no review finding to fix"
            );
        }
        let reason = tr!(
            "Je corrige les retours et je pousse, puis je relis ce qui a changé.",
            "I am fixing the findings and pushing, then I review what changed."
        );
        self.start_own_round(&agent, &[CORRECTION_BRICK, SHIP_BRICK], &reason)?;
        let mut content = self.store().delivery(&agent.id, &merge_request.url)?;
        decide(&mut content, false);
        self.store().save_delivery(&agent.id, &merge_request.url, &content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::DeliveryView;
    use crate::forge::ForgeReading;
    use crate::service::deliveries::tests::small;
    use crate::testing::{Env, MR, reading, refusal};

    const FINDING: &str = "- low | src/export.rs:1 | Le nom est trompeur | On lit autre chose.";

    /// An agent that delivered `MR` with one finding below the threshold.
    async fn delivered_with_a_finding(env: &Env) -> DeliveryRef {
        env.forge.set(MR, Ok(reading()));
        env.forge.set_changes(MR, small());
        let agent = env.launch_with(&["review", "ship"]).await;
        review(env, &agent.id, FINDING, 0).await;
        ship(env, &agent.id).await;
        poll(env).await;
        DeliveryRef {
            agent_id: agent.id,
            url: MR.to_owned(),
            head_sha: Some("abc123".to_owned()),
        }
    }

    async fn review(env: &Env, agent_id: &str, findings: &str, count: u32) {
        let mut input = env.fields_for("review", &[("findings", findings)]);
        input.findings_above_threshold = Some(count);
        env.service.complete_step(agent_id, input).await.expect("review");
    }

    async fn ship(env: &Env, agent_id: &str) {
        env.walk_to(agent_id, "ship").await;
        let input = env.fields_for("ship", &[("mrUrl", MR), ("otherMrs", "none")]);
        env.service.complete_step(agent_id, input).await.expect("ship");
    }

    async fn poll(env: &Env) {
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
    }

    fn push(env: &Env, sha: &str) {
        let pushed = ForgeReading {
            head_sha: sha.to_owned(),
            ..reading()
        };
        env.forge.set(MR, Ok(pushed));
    }

    fn view(env: &Env) -> DeliveryView {
        env.service.delivery_views().expect("views").remove(0)
    }

    async fn state(env: &Env, delivery: &DeliveryRef) -> (FindingsState, Option<usize>) {
        let detail = env.service.delivery_detail(delivery).await.expect("detail");
        (view(env).findings_state, detail.findings.map(|findings| findings.len()))
    }

    #[tokio::test]
    async fn reviews_again_what_the_agent_pushed_when_asked_in_its_channel() {
        let env = Env::new();
        let delivery = delivered_with_a_finding(&env).await;
        assert_eq!(state(&env, &delivery).await, (FindingsState::Fixable, Some(1)));

        env.service
            .send_to_agent(&delivery.agent_id, "Corrige ce retour")
            .expect("send");
        push(&env, "def456");
        poll(&env).await;
        let steps = env.agent(&delivery.agent_id).steps.len();
        env.service
            .on_stop(&delivery.agent_id, &serde_json::json!({}))
            .expect("stop");
        // Before the next look: what was read is known to be of another commit.
        assert_eq!(state(&env, &delivery).await, (FindingsState::Outdated, None));
        assert_eq!(
            view(&env).blocker.as_deref(),
            Some("modifiée depuis la dernière review")
        );

        poll(&env).await;
        let path = env.path(&delivery.agent_id);
        assert_eq!(path[steps..], ["review#2:current", "ship:upcoming"]);
        assert_eq!(state(&env, &delivery).await, (FindingsState::Renewing, None));

        review(&env, &delivery.agent_id, "none", 0).await;
        ship(&env, &delivery.agent_id).await;
        poll(&env).await;
        poll(&env).await;
        assert_eq!(state(&env, &delivery).await, (FindingsState::Current, Some(0)));
        assert_eq!(env.agent(&delivery.agent_id).steps.len(), steps + 2, "once for a push");
    }

    #[tokio::test]
    async fn says_a_first_review_is_under_way_before_it_has_any_finding() {
        let env = Env::new();
        env.forge.set(MR, Ok(reading()));
        env.forge.set_changes(MR, small());
        let agent = env
            .launch(crate::contract::CreateAgentInput {
                steps: Some(vec![PlannedStep::from(REVIEW_BRICK.to_owned())]),
                mr_url: Some(MR.to_owned()),
                ..env.launch_input()
            })
            .await;
        poll(&env).await;
        let delivery = DeliveryRef {
            agent_id: agent.id.clone(),
            url: MR.to_owned(),
            head_sha: Some("abc123".to_owned()),
        };
        assert_eq!(state(&env, &delivery).await, (FindingsState::Renewing, None));
        review(&env, &agent.id, FINDING, 0).await;
        assert_eq!(state(&env, &delivery).await.1, Some(1));
    }

    #[tokio::test]
    async fn waits_for_the_pipeline_of_a_push_before_reviewing_it() {
        let env = Env::new();
        let delivery = delivered_with_a_finding(&env).await;
        let steps = env.agent(&delivery.agent_id).steps.len();
        let running = ForgeReading {
            head_sha: "def456".to_owned(),
            pipeline: crate::contract::PipelineState::Running,
            ..reading()
        };
        env.forge.set(MR, Ok(running));
        poll(&env).await;
        assert_eq!(env.agent(&delivery.agent_id).steps.len(), steps);
        push(&env, "def456");
        poll(&env).await;
        assert_eq!(env.agent(&delivery.agent_id).steps.len(), steps + 2);
    }

    #[tokio::test]
    async fn reviews_the_fixes_only_once_they_are_pushed_and_their_pipeline_passed() {
        let env = Env::new();
        let delivery = delivered_with_a_finding(&env).await;
        let steps = env.agent(&delivery.agent_id).steps.len();
        env.service.fix_findings(&delivery).expect("fix");
        let path = env.path(&delivery.agent_id);
        assert_eq!(path[steps..], ["correction:current", "ship:upcoming"]);
        assert!(refusal(env.service.fix_findings(&delivery)).contains("travaille encore"));

        ship(&env, &delivery.agent_id).await;
        assert_eq!(state(&env, &delivery).await, (FindingsState::Outdated, None));
        let last = env.last_message();
        assert!(last.text.contains("corrections"), "{}", last.text);

        let running = ForgeReading {
            head_sha: "def456".to_owned(),
            pipeline: crate::contract::PipelineState::Running,
            ..reading()
        };
        env.forge.set(MR, Ok(running));
        poll(&env).await;
        assert_eq!(env.agent(&delivery.agent_id).steps.len(), steps + 2);
        assert_eq!(state(&env, &delivery).await, (FindingsState::Outdated, None));

        push(&env, "def456");
        poll(&env).await;
        let path = env.path(&delivery.agent_id);
        assert_eq!(path[steps + 2..], ["review#2:current", "ship:upcoming"]);
        review(&env, &delivery.agent_id, "None.", 0).await;
        ship(&env, &delivery.agent_id).await;
        poll(&env).await;
        assert_eq!(state(&env, &delivery).await, (FindingsState::Current, Some(0)));
        assert_eq!(env.agent(&delivery.agent_id).steps.len(), steps + 4);
    }

    #[tokio::test]
    async fn offers_the_findings_again_when_the_agent_pushed_no_fix() {
        let env = Env::new();
        let delivery = delivered_with_a_finding(&env).await;
        let steps = env.agent(&delivery.agent_id).steps.len();
        env.service.fix_findings(&delivery).expect("fix");
        ship(&env, &delivery.agent_id).await;
        poll(&env).await;
        assert_eq!(env.agent(&delivery.agent_id).steps.len(), steps + 2);
        assert_eq!(state(&env, &delivery).await, (FindingsState::Fixable, Some(1)));
    }

    #[tokio::test]
    async fn offers_to_fix_nothing_when_the_review_found_nothing() {
        let env = Env::new();
        let delivery = crate::service::deliveries::tests::delivered(&env, small()).await;
        assert!(refusal(env.service.fix_findings(&delivery)).contains("pas de retour"));
    }
}
