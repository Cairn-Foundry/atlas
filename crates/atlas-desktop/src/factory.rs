// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the client knows of the factory: the last snapshot of the daemon, kept up to date by its events.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::format;
use crate::model::{
    AgentStatus, AgentView, ApprovalRecord, BrickSummary, CardKind, CardState, CardView, ChannelState, ChannelView,
    ChatMessage, DecisionView, DeliveryView, HabitView, MessageRole, OnboardingStep, PlannedLaunchView, ProjectSummary,
    QuotaView, ServerEvent, SettingScope, SettingView, TaskAuthor, TaskState, TaskView, ThreadActivity, ThreadView,
};

/// Names a thread: the id of its channel, none for the main one.
pub type ThreadKey = Option<String>;

/// What the client holds of a thread.
#[derive(Debug, Default)]
pub struct ThreadData {
    /// False while its messages must be read from the daemon, for the first time or again.
    pub is_loaded: bool,
    pub messages: Vec<Arc<ChatMessage>>,
    /// The messages that came while the thread was being read: newer than what is read.
    arrived_ids: Vec<String>,
    /// Its agents, some of which may have left the factory.
    agents: Vec<Arc<AgentView>>,
    pub decisions: Vec<DecisionView>,
    pub launches: Vec<PlannedLaunchView>,
    pub has_more: bool,
}

#[derive(Debug, Default)]
pub struct Factory {
    /// False until the first snapshot: there is nothing to show yet.
    pub is_loaded: bool,
    pub is_connected: bool,
    pub bricks: Vec<BrickSummary>,
    pub projects: Vec<ProjectSummary>,
    pub agents: Vec<Arc<AgentView>>,
    /// The open channels, the most recently active first.
    pub channels: Vec<Arc<ChannelView>>,
    /// The archived channels, once they were read.
    pub archived_channels: Vec<Arc<ChannelView>>,
    pub archived_channel_count: u32,
    pub cards: HashMap<String, Arc<CardView>>,
    /// Every open task, and the last ones that ended.
    pub tasks: Vec<Arc<TaskView>>,
    pub habits: Vec<HabitView>,
    pub quota: QuotaView,
    /// The open merge requests of the agents, the safest to merge first.
    pub deliveries: Vec<DeliveryView>,
    pub approval_record: ApprovalRecord,
    pub onboarding: OnboardingStep,
    pub settings: Vec<SettingView>,
    pub is_keeping_awake: bool,
    threads: HashMap<ThreadKey, ThreadData>,
    activities: HashMap<ThreadKey, ThreadActivity>,
}

/// Replaces the item `is_same` finds, or adds it at the end.
fn upsert<T>(items: &mut Vec<Arc<T>>, item: Arc<T>, is_same: impl Fn(&T, &T) -> bool) {
    match items.iter_mut().find(|existing| is_same(existing, &item)) {
        Some(existing) => *existing = item,
        None => items.push(item),
    }
}

fn shared<T>(items: Vec<T>) -> Vec<Arc<T>> {
    items.into_iter().map(Arc::new).collect()
}

pub fn count_with(agents: &[Arc<AgentView>], status: AgentStatus) -> usize {
    agents.iter().filter(|agent| agent.status == status).count()
}

/// Whether the master never had this task on the sheet. The ones he wrote are no news to him, nor
/// those that are over.
pub fn is_new_task(task: &TaskView, seen: Option<&BTreeSet<String>>) -> bool {
    let is_from_master = task.origins.iter().any(|origin| origin.author == TaskAuthor::Master);
    let is_over = matches!(task.state, TaskState::Done | TaskState::Dropped);
    !is_from_master && !is_over && seen.is_some_and(|seen| !seen.contains(&task.id))
}

/// Whether the channel waits for the master.
pub fn is_waiting(channel: &ChannelView) -> bool {
    matches!(
        channel.state,
        ChannelState::Question
            | ChannelState::Plan
            | ChannelState::Blocked
            | ChannelState::Report
            | ChannelState::Ready
    )
}

impl Factory {
    pub fn agent(&self, id: &str) -> Option<&Arc<AgentView>> {
        self.agents.iter().find(|agent| agent.id == id)
    }

    pub fn channel(&self, id: &str) -> Option<&Arc<ChannelView>> {
        self.channels
            .iter()
            .chain(&self.archived_channels)
            .find(|channel| channel.id == id)
    }

    pub fn thread(&self, key: &ThreadKey) -> Option<&ThreadData> {
        self.threads.get(key)
    }

    pub fn activity(&self, key: &ThreadKey) -> Option<&ThreadActivity> {
        self.activities.get(key)
    }

    pub fn is_busy(&self, key: &ThreadKey) -> bool {
        self.activity(key).is_some_and(|activity| activity.is_busy)
    }

    /// The agents of a channel: those at work first, then those taken off the board.
    pub fn channel_agents(&self, channel_id: &str) -> (Vec<Arc<AgentView>>, Vec<Arc<AgentView>>) {
        let live = self
            .agents
            .iter()
            .filter(|agent| agent.channel.as_ref().is_some_and(|channel| channel.id == channel_id))
            .cloned()
            .collect();
        let archived = self
            .threads
            .get(&Some(channel_id.to_owned()))
            .into_iter()
            .flat_map(|thread| &thread.agents)
            .filter(|agent| self.agent(&agent.id).is_none())
            .cloned()
            .collect();
        (live, archived)
    }

    /// The agent, among those of the factory then those its thread remembers.
    pub fn known_agent(&self, id: &str) -> Option<&Arc<AgentView>> {
        self.agent(id).or_else(|| {
            self.threads
                .values()
                .flat_map(|thread| &thread.agents)
                .find(|agent| agent.id == id)
        })
    }

    /// The value of a setting for everywhere.
    pub fn setting(&self, key: &str) -> Option<&str> {
        self.settings
            .iter()
            .find(|setting| setting.key == key && setting.scope == SettingScope::Everywhere)
            .map(|setting| setting.value.as_str())
    }

    /// The channels that wait for the master, in the order of the list.
    pub fn waiting_channels(&self) -> impl Iterator<Item = &Arc<ChannelView>> {
        self.channels.iter().filter(|channel| is_waiting(channel))
    }

    /// When the last thing Atlas said in the main thread was written, once it is later than `read_at`.
    pub fn unread_main(&self, read_at: Option<&str>) -> Option<&str> {
        let messages = &self.thread(&None)?.messages;
        let last = messages
            .iter()
            .rfind(|message| message.role == MessageRole::Assistant)?;
        let is_read = read_at
            .and_then(format::parse_date)
            .zip(format::parse_date(&last.created_at))
            .is_some_and(|(read, written)| written <= read);
        (!is_read).then_some(last.created_at.as_str())
    }

    /// What names the wait of a channel, so that the next one is told apart from it; none when
    /// the channel does not wait.
    pub fn wait_of(&self, channel: &ChannelView) -> Option<String> {
        is_waiting(channel).then(|| {
            let mut cards: Vec<_> = self.open_cards(&channel.id).map(|card| card.id.as_str()).collect();
            cards.sort_unstable();
            format!("{:?}:{}", channel.state, cards.join(","))
        })
    }

    /// Whether the master has yet to look at what a channel waits for.
    pub fn is_unseen(&self, channel: &ChannelView, seen: &HashMap<String, String>) -> bool {
        self.wait_of(channel)
            .is_some_and(|wait| seen.get(&channel.id) != Some(&wait))
    }

    /// The tasks whose fate the master must decide.
    pub fn tasks_to_decide(&self) -> impl Iterator<Item = &Arc<TaskView>> {
        self.tasks.iter().filter(|task| task.state == TaskState::Yours)
    }

    /// The merge request an address leads to, whichever tab of its page it names.
    pub fn delivery_of(&self, url: &str) -> Option<&DeliveryView> {
        let page = url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
        self.deliveries.iter().find(|delivery| {
            let tab = page.strip_prefix(delivery.url.as_str());
            matches!(
                tab,
                Some("" | "/diffs" | "/files" | "/commits" | "/pipelines" | "/checks")
            )
        })
    }

    /// The merge requests nothing holds back any more: only the master is missing.
    pub fn deliveries_to_handle(&self) -> impl Iterator<Item = &DeliveryView> {
        self.deliveries.iter().filter(|delivery| delivery.blocker.is_none())
    }

    /// The cards of a channel that wait for the master, those that only inform left out.
    pub fn open_cards(&self, channel_id: &str) -> impl Iterator<Item = &Arc<CardView>> {
        self.cards.values().filter(move |card| {
            let is_informing = matches!(
                card.kind,
                CardKind::Progress | CardKind::Result | CardKind::Exploration | CardKind::Content
            );
            card.channel_id.as_deref() == Some(channel_id) && card.state == CardState::Open && !is_informing
        })
    }

    /// Holds a thread from now on, so that its messages are kept as they come.
    pub fn hold_thread(&mut self, key: ThreadKey) {
        self.threads.entry(key).or_default();
    }

    /// Takes a page of a thread; `is_older` when it comes before what is already held.
    pub fn read_thread(&mut self, key: &ThreadKey, page: ThreadView, is_older: bool) {
        for card in page.cards {
            self.cards.insert(card.id.clone(), Arc::new(card));
        }
        let thread = self.threads.entry(key.clone()).or_default();
        let mut messages = shared(page.messages);
        thread.has_more = page.has_more;
        if is_older {
            messages.retain(|message| thread.messages.iter().all(|held| held.id != message.id));
            messages.append(&mut thread.messages);
            thread.messages = messages;
            return;
        }
        let arrived = std::mem::take(&mut thread.arrived_ids);
        for message in std::mem::take(&mut thread.messages) {
            if arrived.contains(&message.id) {
                upsert(&mut messages, message, |one, other| one.id == other.id);
            }
        }
        thread.messages = messages;
        thread.agents = shared(page.agents);
        thread.decisions = page.decisions;
        thread.launches = page.launches;
        thread.is_loaded = true;
    }

    fn sort_channels(&mut self) {
        self.channels.sort_by(|one, other| other.active_at.cmp(&one.active_at));
    }

    fn receive_channel(&mut self, channel: ChannelView) {
        let channel = Arc::new(channel);
        let is_same = |one: &ChannelView, other: &ChannelView| one.id == other.id;
        if channel.archived_at.is_some() {
            self.channels.retain(|open| open.id != channel.id);
            upsert(&mut self.archived_channels, channel, is_same);
        } else {
            self.archived_channels.retain(|archived| archived.id != channel.id);
            upsert(&mut self.channels, channel, is_same);
            self.sort_channels();
        }
    }

    pub fn apply(&mut self, event: ServerEvent) {
        if let ServerEvent::Snapshot { snapshot } = event {
            self.is_loaded = true;
            self.is_connected = true;
            self.bricks = snapshot.bricks;
            self.projects = snapshot.projects;
            self.agents = shared(snapshot.agents);
            self.channels = shared(snapshot.channels);
            self.sort_channels();
            self.archived_channel_count = snapshot.archived_channel_count;
            self.tasks = shared(snapshot.tasks);
            self.habits = snapshot.habits;
            self.quota = snapshot.quota;
            self.deliveries = snapshot.deliveries;
            self.approval_record = snapshot.approval_record;
            self.onboarding = snapshot.onboarding;
            self.settings = snapshot.settings;
            self.is_keeping_awake = snapshot.is_keeping_awake;
            self.cards
                .extend(snapshot.cards.into_iter().map(|card| (card.id.clone(), Arc::new(card))));
            self.activities = snapshot
                .activities
                .into_iter()
                .map(|activity| (activity.channel_id.clone(), activity))
                .collect();
            // What the threads missed while the connection was down is read again.
            for thread in self.threads.values_mut() {
                thread.is_loaded = false;
                thread.arrived_ids.clear();
            }
            let main = self.threads.entry(None).or_default();
            main.messages = shared(snapshot.messages);
            return;
        }
        if !self.is_loaded {
            return;
        }
        match event {
            ServerEvent::Snapshot { .. } => {}
            ServerEvent::Agent { agent } => {
                upsert(&mut self.agents, Arc::new(*agent), |one, other| one.id == other.id);
            }
            ServerEvent::Archived { agent_id } => self.forget_agent(&agent_id),
            // The daemon sends a message again when it changes, such as a proposal the master decided.
            ServerEvent::Message { message } => {
                if let Some(thread) = self.threads.get_mut(&message.channel_id) {
                    if !thread.is_loaded {
                        thread.arrived_ids.push(message.id.clone());
                    }
                    upsert(&mut thread.messages, Arc::new(*message), |one, other| {
                        one.id == other.id
                    });
                }
            }
            ServerEvent::Task { task } => {
                upsert(&mut self.tasks, Arc::new(*task), |one, other| one.id == other.id);
            }
            ServerEvent::Activity { activity } => {
                self.activities.insert(activity.channel_id.clone(), activity);
            }
            ServerEvent::Channel {
                channel,
                archived_count,
            } => {
                self.archived_channel_count = archived_count;
                self.receive_channel(*channel);
            }
            ServerEvent::ChannelRemoved {
                channel_id,
                archived_count,
            } => {
                self.archived_channel_count = archived_count;
                self.channels.retain(|channel| channel.id != channel_id);
                self.archived_channels.retain(|channel| channel.id != channel_id);
                self.cards
                    .retain(|_, card| card.channel_id.as_deref() != Some(&channel_id));
                self.threads.remove(&Some(channel_id));
            }
            ServerEvent::Card { card } => {
                self.cards.insert(card.id.clone(), Arc::new(*card));
            }
            ServerEvent::Notes {
                channel_id,
                decisions,
                launches,
            } => {
                if let Some(thread) = self.threads.get_mut(&Some(channel_id)) {
                    thread.decisions = decisions;
                    thread.launches = launches;
                }
            }
            ServerEvent::Habits { habits } => self.habits = habits,
            ServerEvent::Quota { quota } => self.quota = quota,
            ServerEvent::Deliveries {
                deliveries,
                approval_record,
            } => {
                self.deliveries = deliveries;
                self.approval_record = approval_record;
            }
            ServerEvent::Settings { settings } => self.settings = settings,
            ServerEvent::Onboarding { step } => self.onboarding = step,
            ServerEvent::MessagesRemoved { message_ids } => {
                for thread in self.threads.values_mut() {
                    thread.messages.retain(|message| !message_ids.contains(&message.id));
                }
            }
            ServerEvent::KeepingAwake { is_keeping_awake } => self.is_keeping_awake = is_keeping_awake,
            ServerEvent::Reset => {
                let main = self.threads.entry(None).or_default();
                main.messages.clear();
                main.has_more = false;
            }
        }
    }

    /// An agent off the board stays known to the thread of its channel.
    fn forget_agent(&mut self, agent_id: &str) {
        let Some(place) = self.agents.iter().position(|agent| agent.id == agent_id) else {
            return;
        };
        let agent = self.agents.remove(place);
        let key = agent.channel.as_ref().map(|channel| channel.id.clone());
        if let Some(thread) = key.and_then(|key| self.threads.get_mut(&Some(key))) {
            upsert(&mut thread.agents, agent, |one, other| one.id == other.id);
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
            "mergeRequests": [], "liveSessionId": null, "report": null, "channel": null, "pendingPlan": null,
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

    pub fn message_json(id: &str, text: &str, channel: Option<&str>) -> Value {
        json!({ "id": id, "role": "user", "kind": "text", "text": text, "card": null, "actions": [],
            "agentId": null, "channelId": channel, "cardId": null, "suggestions": [],
            "createdAt": "2026-01-01T00:00:00Z" })
    }

    fn channel_json(id: &str, active_at: &str, archived_at: Option<&str>) -> Value {
        json!({ "id": id, "title": id, "isNaming": false, "project": null, "ticketRef": null, "summary": null,
            "origin": null, "state": "quiet", "stateDetail": null, "waitingCount": 0, "agentCount": 0,
            "activeAt": active_at, "archivedAt": archived_at })
    }

    /// A factory with its main thread, and nothing in it.
    pub fn empty() -> Factory {
        let mut factory = Factory {
            is_loaded: true,
            ..Factory::default()
        };
        factory.hold_thread(None);
        factory
    }

    pub fn page_json(messages: &[Value], agents: &[Value]) -> ThreadView {
        serde_json::from_value(
            json!({ "messages": messages, "cards": [], "agents": agents, "decisions": [],
            "launches": [], "hasMore": false }),
        )
        .expect("a page")
    }

    pub fn event(value: Value) -> ServerEvent {
        serde_json::from_value(value).expect("an event")
    }

    fn snapshot() -> ServerEvent {
        event(json!({ "type": "snapshot", "snapshot": {
            "language": "en", "bricks": [], "projects": [{ "name": "shop", "path": "/repos/shop" }],
            "agents": [agent_json("a", json!({ "channel": { "id": "c1", "title": "c1" } })), agent_json("b", json!({}))],
            "channels": [channel_json("c1", "2026-01-01", None), channel_json("c2", "2026-01-02", None)],
            "archivedChannelCount": 0,
            "messages": [message_json("m1", "one", None), message_json("m2", "two", None)], "cards": [],
            "tasks": [], "habits": [], "quota": {}, "deliveries": [], "approvalRecord": { "agreed": 0, "disagreed": 0 },
            "activities": [{ "channelId": null,"isBusy": true, "queuedMessageIds": ["m2"], "stoppableRunId": "r1" }],
            "onboarding": "done", "settings": [], "isKeepingAwake": false
        }}))
    }

    pub fn loaded() -> Factory {
        let mut factory = Factory::default();
        factory.apply(snapshot());
        factory
    }

    fn texts(factory: &Factory, key: &ThreadKey) -> Vec<String> {
        let thread = factory.thread(key).expect("a held thread");
        thread.messages.iter().map(|message| message.text.clone()).collect()
    }

    #[test]
    fn a_snapshot_replaces_everything() {
        let factory = loaded();
        assert!(factory.is_loaded && factory.is_connected && factory.is_busy(&None));
        assert_eq!(factory.agents.len(), 2);
        let activity = factory.activity(&None).expect("the main thread is busy");
        assert_eq!(activity.queued_message_ids, ["m2"]);
        assert_eq!(activity.stoppable_run_id.as_deref(), Some("r1"));
        assert_eq!(texts(&factory, &None), ["one", "two"]);
    }

    #[test]
    fn only_what_atlas_said_since_is_unread() {
        let mut factory = empty();
        let mut say = |id: &str, role: &str, at: &str| {
            let mut message = message_json(id, id, None);
            message["role"] = json!(role);
            message["createdAt"] = json!(at);
            factory.apply(event(json!({ "type": "message", "message": message })));
            factory.unread_main(Some("2026-01-01T10:00:00Z")).map(str::to_owned)
        };
        assert_eq!(say("a", "assistant", "2026-01-01T10:00:00Z"), None);
        assert_eq!(say("b", "user", "2026-01-01T11:00:00Z"), None);
        let later = "2026-01-01T12:00:00Z";
        assert_eq!(say("c", "assistant", later).as_deref(), Some(later));
    }

    #[test]
    fn a_wait_already_seen_is_marked_again_only_when_it_is_another_one() {
        let mut factory = loaded();
        let mut send = |state: &str, seen: &HashMap<String, String>| {
            let mut channel = channel_json("c1", "2026-01-03", None);
            channel["state"] = json!(state);
            factory.apply(event(
                json!({ "type": "channel", "channel": channel, "archivedCount": 0 }),
            ));
            let channel = factory.channel("c1").expect("a channel");
            (factory.is_unseen(channel, seen), factory.wait_of(channel))
        };
        let nothing = HashMap::new();
        for state in ["working", "planned", "done", "merged", "quiet"] {
            assert_eq!(send(state, &nothing), (false, None), "{state}");
        }
        let (is_unseen, wait) = send("ready", &nothing);
        assert!(is_unseen);
        let seen = HashMap::from([("c1".to_owned(), wait.expect("it waits"))]);
        assert!(!send("ready", &seen).0);
        assert!(send("blocked", &seen).0);
    }

    #[test]
    fn a_task_is_new_until_it_was_on_the_sheet_unless_the_master_wrote_it() {
        let task = |author: &str, state: &str| -> TaskView {
            let task = json!({ "id": "t", "title": "Task", "summary": "", "sections": [], "state": state,
                "kind": "fix", "rank": 0, "isSorted": true, "isOutdated": false,
                "origins": [{ "author": author }], "conditions": [], "priority": "normal", "comments": [],
                "isAnswering": false, "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z" });
            serde_json::from_value(task).expect("a task")
        };
        let (nothing, seen) = (BTreeSet::new(), BTreeSet::from(["t".to_owned()]));
        assert!(is_new_task(&task("orchestrator", "waiting"), Some(&nothing)));
        assert!(!is_new_task(&task("orchestrator", "waiting"), Some(&seen)));
        assert!(!is_new_task(&task("master", "waiting"), Some(&nothing)));
        assert!(!is_new_task(&task("orchestrator", "done"), Some(&nothing)));
        assert!(!is_new_task(&task("orchestrator", "waiting"), None));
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
    }

    #[test]
    fn an_archived_agent_stays_with_its_channel() {
        let mut factory = loaded();
        let key = Some("c1".to_owned());
        factory.hold_thread(key.clone());
        factory.apply(event(json!({ "type": "archived", "agentId": "a" })));
        assert!(factory.agent("a").is_none());
        let (live, archived) = factory.channel_agents("c1");
        assert!(live.is_empty());
        assert_eq!(archived[0].id, "a");
    }

    #[test]
    fn a_message_is_replaced_removed_and_the_main_thread_emptied() {
        let mut factory = loaded();
        factory.apply(event(
            json!({ "type": "message", "message": message_json("m1", "changed", None) }),
        ));
        assert_eq!(texts(&factory, &None), ["changed", "two"]);
        factory.apply(event(json!({ "type": "messagesRemoved", "messageIds": ["m1"] })));
        assert_eq!(texts(&factory, &None), ["two"]);
        factory.apply(event(json!({ "type": "reset" })));
        assert!(texts(&factory, &None).is_empty());
        assert_eq!(factory.agents.len(), 2);
    }

    #[test]
    fn a_message_that_comes_while_its_thread_is_read_is_not_lost() {
        let mut factory = loaded();
        let key = Some("c1".to_owned());
        factory.hold_thread(key.clone());
        let newer = message_json("n2", "newer", Some("c1"));
        factory.apply(event(json!({ "type": "message", "message": newer })));
        factory.read_thread(&key, page_json(&[message_json("n1", "read", Some("c1"))], &[]), false);
        assert_eq!(texts(&factory, &key), ["read", "newer"]);
        let older = page_json(&[message_json("n0", "older", Some("c1"))], &[]);
        factory.read_thread(&key, older, true);
        assert_eq!(texts(&factory, &key), ["older", "read", "newer"]);
    }

    #[test]
    fn a_new_snapshot_has_the_threads_read_again() {
        let mut factory = loaded();
        let key = Some("c1".to_owned());
        factory.read_thread(&key, page_json(&[message_json("n1", "gone", Some("c1"))], &[]), false);
        factory.apply(snapshot());
        assert!(!factory.thread(&key).expect("still held").is_loaded);
        factory.read_thread(&key, page_json(&[], &[]), false);
        assert!(texts(&factory, &key).is_empty());
    }

    #[test]
    fn a_channel_moves_between_the_list_and_the_archives() {
        let mut factory = loaded();
        let order = |factory: &Factory| -> Vec<String> { factory.channels.iter().map(|one| one.id.clone()).collect() };
        assert_eq!(order(&factory), ["c2", "c1"]);
        let mut send = |channel: Value, count: u32| {
            factory.apply(event(
                json!({ "type": "channel", "channel": channel, "archivedCount": count }),
            ));
            order(&factory)
        };
        assert_eq!(send(channel_json("c1", "2026-01-03", None), 0), ["c1", "c2"]);
        assert_eq!(send(channel_json("c1", "2026-01-03", Some("2026-01-04")), 1), ["c2"]);
        assert_eq!(send(channel_json("c1", "2026-01-05", None), 0), ["c1", "c2"]);
        assert!(factory.archived_channels.is_empty());
    }

    #[test]
    fn finds_the_merge_request_of_an_address_and_of_its_tabs() {
        let mut factory = loaded();
        let url = "https://example.com/shop/-/merge_requests/1";
        factory.apply(event(json!({ "type": "deliveries",
            "approvalRecord": { "agreed": 0, "disagreed": 0 },
            "deliveries": [{ "agentId": "a", "url": url, "headSha": "abc", "title": "feat: export", "project": "shop",
                "channelId": null, "state": "open", "pipeline": "success", "kind": "feature", "risk": null,
                "reasons": [], "added": 1, "removed": 0, "blocker": null, "isEnvironmentOpen": false,
                "targetBranch": "main", "hasConflicts": false, "hasFeedback": false, "isApprovedOnForge": false,
                "approval": null, "assigned": null, "findingsState": "current",
                "mergeOptions": { "deletesBranch": true, "squashes": false } }] })));
        let is_found = |suffix: &str| factory.delivery_of(&format!("{url}{suffix}")).is_some();
        assert!(["", "/", "/diffs", "/diffs?tab=1", "#note_4"].into_iter().all(is_found));
        assert!(!is_found("2"), "another merge request");
        assert!(!is_found("/diffs/file"), "a page Atlas does not have");
    }

    #[test]
    fn ignores_what_comes_before_the_first_snapshot() {
        let mut factory = Factory::default();
        factory.apply(event(json!({ "type": "agent", "agent": agent_json("a", json!({})) })));
        assert!(factory.agents.is_empty());
    }
}
