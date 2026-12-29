// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Steps the master validates: what the agent submits waits in the registry until he decides in the interface.

use crate::clock::iso;
use crate::contract::{AgentStatus, CardKind, MessageAction, MessageKind, PlanDecision, PlanDecisionInput, StepOutput};
use crate::error::{Result, refuse};
use crate::language::tr;
use crate::store::{AgentPatch, AgentRecord, StepPatch, StepRecord};

use super::channels::plan_card;
use super::{AgentService, Alert};

/// Refuses an agent that hands its step over again while the master has not decided.
pub(super) fn require_no_pending_plan(agent: &AgentRecord) -> Result<()> {
    if agent.current_step().is_some_and(|step| step.submitted_at.is_some()) {
        refuse!(
            "ton plan attend la décision du maître dans l'interface : termine ton tour",
            "your plan waits for the decision of the master in the interface: end your turn"
        );
    }
    Ok(())
}

impl AgentService {
    /// Keeps what the step hands over until the master decides. The call is not held and nothing
    /// times out: he may answer hours later, after a restart of the daemon.
    pub(super) fn submit_plan(
        &self,
        agent_id: &str,
        step_id: &str,
        output: StepOutput,
        findings: Option<u32>,
    ) -> Result<String> {
        // Read again: the checks before the submission may have let another call through.
        let agent = self.store().require_agent(agent_id)?;
        require_no_pending_plan(&agent)?;
        let step = self.require_current(&agent)?;
        if step.id != step_id {
            refuse!(
                "cette étape n'est plus l'étape courante : appelle next_step",
                "this step is no longer the current one: call next_step"
            );
        }
        let submitted_at = iso(self.now());
        self.store().update_step(
            &step.id,
            StepPatch {
                output: Some(Some(output)),
                findings: Some(findings),
                submitted_at: Some(Some(submitted_at.clone())),
                submissions: Some(step.submissions + 1),
                ..StepPatch::default()
            },
        )?;
        let agent = self.update(
            agent_id,
            AgentPatch {
                status: Some(AgentStatus::Waiting),
                status_reason: Some(Some(tr!("Plan à valider", "Plan to validate"))),
                waiting_since: Some(Some(agent.waiting_since.clone().unwrap_or(submitted_at))),
                stop_blocks: Some(0),
                ..AgentPatch::default()
            },
        )?;
        let text = tr!(
            "Le plan de {} attend votre validation.",
            "The plan of {} waits for your validation.",
            agent.ticket_ref
        );
        let content = plan_card(&agent, self.require_current(&agent)?);
        self.alert_master(
            &text,
            Some(&agent),
            Alert::new(MessageKind::Plan, vec![MessageAction::Session]).with_card(CardKind::Plan, content),
        )?;
        Ok(
            "Plan submitted to the master in the interface. End your turn now without any other action; \
            his decision reaches you here or in a new session."
                .to_owned(),
        )
    }

    /// The master approves the plan he read, which closes its step, or sends it back with a comment.
    pub async fn decide_plan(&self, agent_id: &str, input: PlanDecisionInput) -> Result<()> {
        let agent = self.store().require_agent(agent_id)?;
        let step = pending_step(&agent, &input)?.clone();
        match input.decision {
            PlanDecision::Approve => self.approve_plan(agent_id, &step).await,
            PlanDecision::RequestChanges { comment } => {
                let comment = comment.trim();
                if comment.is_empty() {
                    refuse!(
                        "indiquez ce que l'agent doit changer dans son plan",
                        "say what the agent must change in its plan"
                    );
                }
                // Sending the message withdraws the plan.
                self.send_to_agent(
                    agent_id,
                    &format!(
                        "The master requests changes to your plan: {comment}\n\
                         Revise it, then submit it again with complete_step."
                    ),
                )?;
                Ok(())
            }
        }
    }

    async fn approve_plan(&self, agent_id: &str, step: &StepRecord) -> Result<()> {
        // Withdrawn before the first await: a second decision taken meanwhile finds nothing.
        self.withdraw_plan(agent_id)?;
        let output = step.output.clone().unwrap_or_default();
        let reply = match self.close_step(agent_id, &step.id, output, step.findings).await {
            Ok(reply) => reply,
            Err(error) => {
                // The master can decide again once what refused the step is mended.
                self.store().update_step(
                    &step.id,
                    StepPatch {
                        submitted_at: Some(step.submitted_at.clone()),
                        ..StepPatch::default()
                    },
                )?;
                self.update(agent_id, AgentPatch::default())?;
                return Err(error);
            }
        };
        // A session still open carries on with the next step: nobody else would hand it its brief.
        if self.has_live_session(agent_id) {
            self.send_to_agent(agent_id, &format!("The master approved your plan. {reply}"))?;
        }
        Ok(())
    }

    /// Forgets the plan waiting for a decision, if any: the agent moved on without one.
    pub(super) fn withdraw_plan(&self, agent_id: &str) -> Result<()> {
        let agent = self.store().require_agent(agent_id)?;
        if let Some(step) = agent.current_step().filter(|step| step.submitted_at.is_some()) {
            self.store().update_step(
                &step.id,
                StepPatch {
                    submitted_at: Some(None),
                    ..StepPatch::default()
                },
            )?;
            self.update(agent_id, AgentPatch::default())?;
        }
        Ok(())
    }
}

/// The step the decision is about, refused when it is stale: already decided, replaced by a later
/// version, or left by an agent stopped, archived or moved to other steps.
fn pending_step<'a>(agent: &'a AgentRecord, input: &PlanDecisionInput) -> Result<&'a StepRecord> {
    if agent.archived_at.is_some() {
        refuse!("{} est archivé", "{} is archived", agent.ticket_ref);
    }
    let Some(step) = agent.current_step().filter(|step| step.submitted_at.is_some()) else {
        refuse!(
            "aucun plan de {} n'attend de décision",
            "no plan of {} waits for a decision",
            agent.ticket_ref
        );
    };
    if step.id != input.step_id || step.submissions != input.version {
        refuse!(
            "ce plan a été remplacé : lisez la version affichée avant de décider",
            "this plan was replaced: read the version shown before deciding"
        );
    }
    Ok(step)
}
