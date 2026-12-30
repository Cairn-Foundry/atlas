// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Claude Code's hooks report about an agent's session, and what Atlas answers.

use serde_json::Value;

use crate::clock::elapsed_ms;
use crate::contract::AgentStatus;
use crate::error::Result;
use crate::prompts::session_start_brief;
use crate::store::{AgentPatch, AgentRecord};

use super::{AgentService, Anomaly, Event, Wakeup};

const MAX_STOP_BLOCKS: u32 = 3;

impl AgentService {
    /// The agent back at work after waiting for the master: the wait is counted apart from the step.
    pub(super) fn back_to_work_patch(&self, agent: &AgentRecord) -> AgentPatch {
        let waited = agent
            .waiting_since
            .as_deref()
            .map_or(0, |since| elapsed_ms(since, self.now()));
        AgentPatch {
            status: Some(AgentStatus::Working),
            status_reason: Some(None),
            waiting_since: Some(None),
            step_wait_ms: Some(agent.step_wait_ms + waited),
            ..AgentPatch::default()
        }
    }

    /// UserPromptSubmit: the master answered in the terminal, the agent is back to work.
    pub fn on_user_prompt(&self, agent_id: &str, prompt: Option<&str>) -> Result<()> {
        if let (Some(live), Some(prompt)) = (self.live(agent_id), prompt) {
            let mut state = live.state();
            if let Some(index) = state
                .atlas_prompts
                .iter()
                .position(|candidate| candidate.trim() == prompt.trim())
            {
                state.atlas_prompts.remove(index);
                return Ok(());
            }
        }
        let agent = self.store().require_agent(agent_id)?;
        match agent.status {
            AgentStatus::Waiting | AgentStatus::Blocked => {
                // A plan the master discusses here is no longer the one to decide on.
                self.withdraw_plan(agent_id)?;
                self.update(agent_id, self.back_to_work_patch(&agent))?;
            }
            // Asked something once its work is delivered: at work again until its turn ends.
            AgentStatus::Done => {
                self.update(agent_id, Self::working_patch())?;
            }
            AgentStatus::Working => {}
        }
        Ok(())
    }

    /// Stop hook: an agent with work left is sent back to `next_step`. Capped so a confused agent
    /// cannot loop forever. An agent that ends its turn to wait for its subagents or a background
    /// command is woken when they finish: sent back, it would only poll them, at a cost in tokens,
    /// and the `next_step` it calls would give it its chances back each time. Returns the reason
    /// the stop is refused, none when the agent may stop.
    pub fn on_stop(&self, agent_id: &str, payload: &Value) -> Result<Option<&'static str>> {
        self.unpause(agent_id);
        let agent = self.store().require_agent(agent_id)?;
        // A reopened agent has no step to go back to: the turn it ends was all it was asked. What it
        // left running may never end, such as a server: it does not keep it at work.
        if agent.is_reopened() {
            self.delivered_again(agent_id)?;
            return Ok(None);
        }
        // Woken again by its background tasks, the agent stays as it is until they are done.
        if has_background_work(payload) {
            return Ok(None);
        }
        if agent.status != AgentStatus::Working || agent.stop_blocks >= MAX_STOP_BLOCKS {
            return Ok(None);
        }
        self.update(
            agent_id,
            AgentPatch {
                stop_blocks: Some(agent.stop_blocks + 1),
                ..AgentPatch::default()
            },
        )?;
        Ok(Some(
            "Your Atlas step is not closed, and nobody will take your work over if you stop here. \
             If you have not read its instructions yet or are unsure what is expected, call next_step. \
             If work is left, carry on with it. If the step is finished and checked, call complete_step. \
             If you need a decision from the master, call ask_user; if you cannot move on, call block.",
        ))
    }

    /// PostToolUse: delivers the master's broadcasts while the agent works.
    pub fn on_post_tool_use(&self, agent_id: &str) -> Result<Option<String>> {
        self.unpause(agent_id);
        if let Some(live) = self.live(agent_id) {
            live.state().is_idle_reported = false;
        }
        let messages = self.store().take_pending_broadcasts(agent_id)?;
        if messages.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            messages
                .iter()
                .map(|text| format!("Message of the master to all the agents: {text}"))
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }

    /// SessionStart: who the session is, where it stands in its workflow, and the standing rules.
    pub fn on_session_start(&self, agent_id: &str) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        let current = match agent.current_step() {
            Some(step) => Some((step, self.brick(&step.brick_id)?)),
            None => None,
        };
        let mut brief = session_start_brief(
            &agent,
            current.as_ref().map(|(step, brick)| (*step, brick)),
            &self.projects().list_global_notes()?,
            &self.projects().list()?,
        );
        let messages = self
            .live(agent_id)
            .map(|live| std::mem::take(&mut live.state().pending_messages))
            .unwrap_or_default();
        for message in messages {
            brief.push_str(&format!(
                "\n\nMessage for you, sent while your session was closed:\n{message}"
            ));
        }
        Ok(brief)
    }

    /// Notification (idle prompt): the session waits for input. Expected while the master is asked;
    /// while the agent should be working it is stuck (a launch that lost its prompt, a turn ended
    /// without closing the step), and nobody would notice: the orchestrator is woken.
    pub fn on_idle(&self, agent_id: &str) -> Result<()> {
        let agent = self.store().require_agent(agent_id)?;
        // A turn the master interrupts ends without the Stop hook.
        if agent.is_reopened() {
            self.delivered_again(agent_id)?;
            return Ok(());
        }
        self.emit(Event::Agent(Box::new(agent.clone())));
        let Some(live) = self.live(agent_id) else {
            return Ok(());
        };
        if agent.status != AgentStatus::Working || self.is_paused(agent_id) {
            return Ok(());
        }
        if std::mem::replace(&mut live.state().is_idle_reported, true) {
            return Ok(());
        }
        self.send_wakeup(Wakeup::Anomaly(Anomaly::Idle {
            agent_id: agent_id.to_owned(),
        }));
        Ok(())
    }
}

/// Whether the Stop payload lists a background task still running. Claude Code names
/// `background_tasks` the subagents, commands and monitors that will wake the session again; a
/// task with a final status no longer will.
fn has_background_work(payload: &Value) -> bool {
    const FINISHED: [&str; 5] = ["completed", "failed", "killed", "stopped", "cancelled"];
    payload
        .get("background_tasks")
        .and_then(Value::as_array)
        .is_some_and(|tasks| {
            tasks.iter().any(|task| {
                !task
                    .get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|status| FINISHED.contains(&status))
            })
        })
}
