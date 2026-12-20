// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the client knows of the factory: the last snapshot of the daemon, kept up to date by its events.

use std::sync::Arc;

use crate::model::{AgentView, BrickSummary, ChatMessage, ProjectSummary, ServerEvent};

#[derive(Debug, Default)]
pub struct Factory {
    /// False until the first snapshot: there is nothing to show yet.
    pub is_loaded: bool,
    pub is_connected: bool,
    pub bricks: Vec<BrickSummary>,
    pub projects: Vec<ProjectSummary>,
    pub agents: Vec<Arc<AgentView>>,
    pub messages: Vec<Arc<ChatMessage>>,
    pub is_orchestrator_busy: bool,
    /// The master's messages whose run has not started.
    pub queued_message_ids: Vec<String>,
    /// The orchestrator's run the master may stop.
    pub stoppable_run_id: Option<String>,
    pub is_keeping_awake: bool,
}

/// Replaces the item `is_same` finds, or adds it at the end.
fn upsert<T>(items: &mut Vec<Arc<T>>, item: T, is_same: impl Fn(&T, &T) -> bool) {
    match items.iter_mut().find(|existing| is_same(existing, &item)) {
        Some(existing) => *existing = Arc::new(item),
        None => items.push(Arc::new(item)),
    }
}

impl Factory {
    pub fn agent(&self, id: &str) -> Option<&Arc<AgentView>> {
        self.agents.iter().find(|agent| agent.id == id)
    }

    pub fn apply(&mut self, event: ServerEvent) {
        if let ServerEvent::Snapshot { snapshot } = event {
            self.is_loaded = true;
            self.is_connected = true;
            self.bricks = snapshot.bricks;
            self.projects = snapshot.projects;
            self.agents = snapshot.agents.into_iter().map(Arc::new).collect();
            self.messages = snapshot.messages.into_iter().map(Arc::new).collect();
            self.is_orchestrator_busy = snapshot.orchestrator_busy;
            self.queued_message_ids = snapshot.queued_message_ids;
            self.stoppable_run_id = snapshot.stoppable_run_id;
            self.is_keeping_awake = snapshot.is_keeping_awake;
            return;
        }
        if !self.is_loaded {
            return;
        }
        match event {
            ServerEvent::Snapshot { .. } => {}
            ServerEvent::Agent { agent } => upsert(&mut self.agents, *agent, |one, other| one.id == other.id),
            ServerEvent::Archived { agent_id } => self.agents.retain(|agent| agent.id != agent_id),
            // The daemon sends a message again when it changes, such as a proposal the master decided.
            ServerEvent::Message { message } => upsert(&mut self.messages, *message, |one, other| one.id == other.id),
            ServerEvent::Orchestrator { busy } => self.is_orchestrator_busy = busy,
            ServerEvent::Queued { message_ids } => self.queued_message_ids = message_ids,
            ServerEvent::Running { run_id } => self.stoppable_run_id = run_id,
            ServerEvent::MessagesRemoved { message_ids } => {
                self.messages.retain(|message| !message_ids.contains(&message.id));
            }
            ServerEvent::KeepingAwake { is_keeping_awake } => self.is_keeping_awake = is_keeping_awake,
            ServerEvent::Reset => self.messages.clear(),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// An agent as the daemon sends it, with `changes` laid over it.
    pub fn agent_json(id: &str, changes: Value) -> Value {
        let mut agent = json!({
            "id": id, "ticketRef": id.to_uppercase(), "title": "Title", "repoName": "shop", "repoPath": "/repos/shop",
            "worktreePath": "/worktrees/shop", "branch": "work", "extraRepos": [], "stepId": "code", "steps": [],
            "summary": { "tokens": null, "activeMs": null, "waitMs": null, "toolCalls": null,
                "doneStepCount": 0, "stepCount": 0, "loopPassCount": 0 },
            "status": "working", "statusReason": null, "stepStartedAt": "2026-01-01T00:00:00Z", "waitingSince": null,
            "mergeRequests": [], "liveSessionId": null, "report": null, "feature": null, "pendingPlan": null,
            "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z"
        });
        for (key, value) in changes.as_object().expect("an object of changes") {
            agent[key] = value.clone();
        }
        agent
    }

    pub fn agent(id: &str, changes: Value) -> AgentView {
        serde_json::from_value(agent_json(id, changes)).expect("an agent")
    }

    fn message_json(id: &str, text: &str) -> Value {
        json!({ "id": id, "role": "user", "kind": "text", "text": text, "card": null, "actions": [],
            "agentId": null, "createdAt": "2026-01-01T00:00:00Z" })
    }

    fn event(value: Value) -> ServerEvent {
        serde_json::from_value(value).expect("an event")
    }

    fn loaded() -> Factory {
        let mut factory = Factory::default();
        factory.apply(event(json!({ "type": "snapshot", "snapshot": {
            "language": "en", "bricks": [], "projects": [{ "name": "shop", "path": "/repos/shop" }],
            "agents": [agent_json("a", json!({})), agent_json("b", json!({}))],
            "messages": [message_json("m1", "one"), message_json("m2", "two")],
            "orchestratorBusy": true, "queuedMessageIds": ["m2"], "stoppableRunId": "r1", "isKeepingAwake": false
        }})));
        factory
    }

    #[test]
    fn a_snapshot_replaces_everything() {
        let factory = loaded();
        assert!(factory.is_loaded && factory.is_connected && factory.is_orchestrator_busy);
        assert_eq!(factory.agents.len(), 2);
        assert_eq!(factory.queued_message_ids, ["m2"]);
        assert_eq!(factory.stoppable_run_id.as_deref(), Some("r1"));
    }

    #[test]
    fn an_agent_sent_again_keeps_its_place_and_a_new_one_goes_last() {
        let mut factory = loaded();
        factory.apply(event(
            json!({ "type": "agent", "agent": agent_json("a", json!({ "title": "New" })) }),
        ));
        factory.apply(event(json!({ "type": "agent", "agent": agent_json("c", json!({})) })));
        let titles: Vec<_> = factory
            .agents
            .iter()
            .map(|agent| (agent.id.as_str(), agent.title.as_str()))
            .collect();
        assert_eq!(titles, [("a", "New"), ("b", "Title"), ("c", "Title")]);
        factory.apply(event(json!({ "type": "archived", "agentId": "a" })));
        assert!(factory.agent("a").is_none());
    }

    #[test]
    fn a_message_is_replaced_removed_and_the_thread_emptied() {
        let mut factory = loaded();
        factory.apply(event(
            json!({ "type": "message", "message": message_json("m1", "changed") }),
        ));
        assert_eq!(factory.messages[0].text, "changed");
        factory.apply(event(json!({ "type": "messagesRemoved", "messageIds": ["m1"] })));
        assert_eq!(factory.messages.len(), 1);
        factory.apply(event(json!({ "type": "reset" })));
        assert!(factory.messages.is_empty());
        assert_eq!(factory.agents.len(), 2);
    }

    #[test]
    fn reads_the_events_whose_fields_are_in_camel_case() {
        let mut factory = loaded();
        factory.apply(event(json!({ "type": "running", "runId": null })));
        factory.apply(event(json!({ "type": "queued", "messageIds": [] })));
        factory.apply(event(json!({ "type": "keepingAwake", "isKeepingAwake": true })));
        assert_eq!(factory.stoppable_run_id, None);
        assert!(factory.queued_message_ids.is_empty() && factory.is_keeping_awake);
    }

    #[test]
    fn ignores_what_comes_before_the_first_snapshot() {
        let mut factory = Factory::default();
        factory.apply(event(json!({ "type": "agent", "agent": agent_json("a", json!({})) })));
        assert!(factory.agents.is_empty());
    }
}
