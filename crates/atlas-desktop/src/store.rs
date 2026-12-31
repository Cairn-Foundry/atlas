// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The state every view reads: the factory as the daemon tells it, the connection, and the calls in flight.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_channel::Sender;
use atlas_i18n::tr;
use atlas_link::routes;
use chrono::{DateTime, Utc};
use gpui_kit::{App, AppContext as _, Context, EventEmitter, Task};
use serde::Deserialize;

use crate::client::{ApiError, DaemonClient};
use crate::connection;
use crate::factory::{Factory, ThreadData, ThreadKey};
use crate::format;
use crate::model::{
    AgentView, ChannelView, DeliveryDetail, DeliveryView, DiscussionView, FindingsState, JobView, OnboardingStep,
    PipelineState, ReviewProgress, ReviewThreadView, ServerEvent, ThreadView, TriageField, TriageView,
};
use crate::preferences::Preferences;
use crate::settings::Tab;

const MAX_RETRY_DELAY: Duration = Duration::from_secs(10);
const FIRST_RETRY_DELAY: Duration = Duration::from_millis(500);
/// Failed attempts after which the daemon itself is looked for again, and started if it is gone.
const ATTEMPTS_BEFORE_RESTART: u32 = 3;
/// A short cut, such as a daemon restarting, is not worth a notice.
const OFFLINE_NOTICE_DELAY: Duration = Duration::from_millis(1500);
/// Elapsed times are shown in minutes.
const CLOCK_INTERVAL: Duration = Duration::from_secs(15);
/// Between two looks at a pipeline on the sheet, while its jobs run and once they are over.
const RUNNING_JOBS_INTERVAL: Duration = Duration::from_secs(10);
const ENDED_JOBS_INTERVAL: Duration = Duration::from_secs(60);
/// Between two looks at the comments of the merge request on the sheet.
const THREADS_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    Connecting,
    Failed(String),
    Connected,
}

/// Where a call started by a button stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Pending,
    Failed(ApiError),
    Done,
}

/// What the window shows, picked on the rail or in the list of the channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Channels,
    /// The channels, with the archived ones in the list.
    Archives,
    Tasks,
    /// The merge requests to read and merge.
    Deliveries,
    /// The settings, opened on that tab.
    Settings(Tab),
}

enum StreamUpdate {
    Client(DaemonClient),
    Event(Box<ServerEvent>),
    Lost,
    Failed(String),
}

pub struct LanguageChanged;

/// What is read of a channel that was just opened: the rest comes with the events.
#[derive(Deserialize)]
struct CreatedChannel {
    id: String,
}

/// The changes of a merge request at one of its commits.
pub struct ReadDelivery {
    pub url: String,
    pub head_sha: Option<String>,
    /// Where its review stood: the report comes with its end, on the same commit.
    pub review: Option<ReviewProgress>,
    /// The same for a merge request of an agent.
    pub findings_state: FindingsState,
    /// Where its pipeline stood: an environment is deployed by its end.
    pub pipeline: PipelineState,
    /// None while it is being read, else what was read or why it could not be.
    pub detail: Option<Result<Arc<DeliveryDetail>, String>>,
}

/// What the menu of a channel begins in its view, where the user goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelAct {
    Rename,
    Delete,
}

/// The key of what is changed of the people and labels of a merge request.
pub fn triage_key(url: &str) -> String {
    format!("triage:{url}")
}

/// The key of what is answered to a thread of comments.
pub fn thread_key(thread_id: &str) -> String {
    format!("thread:{thread_id}")
}

/// The people and the labels of a merge request.
pub struct ReadTriage {
    pub url: String,
    /// None while they are read for the first time.
    pub triage: Option<Result<TriageView, String>>,
}

/// What was read of a delivery, each part with the commit it is about.
#[derive(Default)]
struct Aside {
    detail: Option<(Option<String>, Arc<DeliveryDetail>)>,
    jobs: Option<(Option<String>, Vec<JobView>)>,
    triage: Option<TriageView>,
    threads: Option<Arc<Vec<ReviewThreadView>>>,
}

/// The open comments of the merge request on the sheet, read again for as long as it stays there.
pub struct ReadThreads {
    pub url: String,
    /// None while they are read for the first time.
    pub threads: Option<Result<Arc<Vec<ReviewThreadView>>, String>>,
    _reading: Task<()>,
}

#[cfg(test)]
impl ReadThreads {
    pub fn showing(url: String, threads: Vec<ReviewThreadView>) -> Self {
        Self {
            url,
            threads: Some(Ok(Arc::new(threads))),
            _reading: Task::ready(()),
        }
    }
}

/// The jobs of the merge request on the sheet, read again for as long as it stays there.
pub struct ReadJobs {
    pub url: String,
    head_sha: Option<String>,
    pipeline: PipelineState,
    /// None while they are read for the first time.
    pub jobs: Option<Result<Vec<JobView>, String>>,
    _reading: Task<()>,
}

#[cfg(test)]
impl ReadJobs {
    pub fn showing(delivery: &ReadDelivery, jobs: Vec<JobView>) -> Self {
        Self {
            url: delivery.url.clone(),
            head_sha: delivery.head_sha.clone(),
            pipeline: delivery.pipeline,
            jobs: Some(Ok(jobs)),
            _reading: Task::ready(()),
        }
    }
}

pub struct Store {
    pub factory: Factory,
    pub gate: Gate,
    pub is_offline: bool,
    pub now: DateTime<Utc>,
    pub section: Section,
    /// The thread that is shown, or that comes back once the session or the settings are left.
    pub thread: ThreadKey,
    /// The agent whose session is shown in place of the thread.
    pub opened_agent_id: Option<String>,
    /// Why the shown thread could not be read, none while it can.
    pub thread_failure: Option<String>,
    /// What was read of the delivery that is shown, none until it is.
    pub delivery: Option<ReadDelivery>,
    pub jobs: Option<ReadJobs>,
    /// The merge request to show, until the view of the deliveries takes it.
    pub wanted_delivery: Option<String>,
    /// The task to show, until the view of the tasks takes it.
    pub wanted_task: Option<String>,
    /// What to begin in a channel, until its view takes it.
    pub wanted_act: Option<(String, ChannelAct)>,
    /// The merge request that is discussed beside its sheet, and the thread of its discussion.
    pub discussion: Option<(String, String)>,
    /// What to write in the field of the discussion, until its panel takes it.
    pub wanted_words: Option<String>,
    /// Who the delivery on the sheet is given to and its labels.
    pub triage: Option<ReadTriage>,
    pub threads: Option<ReadThreads>,
    /// What was read of the deliveries that left the sheet, by address: it is shown at once when
    /// they come back, while it is read again.
    aside: HashMap<String, Aside>,
    /// The channels the user opened himself and did nothing with yet.
    begun: HashSet<String>,
    client: Option<DaemonClient>,
    calls: HashMap<String, Call>,
    _clock: Task<()>,
}

impl EventEmitter<LanguageChanged> for Store {}

/// Waits before the next attempt, longer after each failure.
pub fn retry_delay(attempt: u32) -> Duration {
    FIRST_RETRY_DELAY
        .saturating_mul(2_u32.saturating_pow(attempt))
        .min(MAX_RETRY_DELAY)
}

/// Follows the daemon for as long as someone listens. Blocking: it has its own thread.
fn follow_daemon(updates: &Sender<StreamUpdate>) {
    let mut client = match connection::connect() {
        Ok(client) => client,
        Err(reason) => {
            let _ = updates.send_blocking(StreamUpdate::Failed(reason));
            return;
        }
    };
    if updates.send_blocking(StreamUpdate::Client(client.clone())).is_err() {
        return;
    }
    let mut attempt = 0;
    loop {
        if let Some(mut events) = client.open_events() {
            while let Some(event) = events.next_event::<ServerEvent>() {
                // The snapshot opens every stream: past it the connection is known to work.
                if matches!(event, ServerEvent::Snapshot { .. }) {
                    attempt = 0;
                }
                if updates.send_blocking(StreamUpdate::Event(Box::new(event))).is_err() {
                    return;
                }
            }
        }
        if updates.send_blocking(StreamUpdate::Lost).is_err() {
            return;
        }
        std::thread::sleep(retry_delay(attempt));
        attempt += 1;
        if attempt >= ATTEMPTS_BEFORE_RESTART {
            match connection::connect() {
                Ok(found) => {
                    client = found;
                    if updates.send_blocking(StreamUpdate::Client(client.clone())).is_err() {
                        return;
                    }
                }
                Err(error) => eprintln!("[atlas] {error}"),
            }
        }
    }
}

impl Store {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CLOCK_INTERVAL).await;
                let ticked = this.update(cx, |this, cx| {
                    this.now = Utc::now();
                    cx.notify();
                });
                if ticked.is_err() {
                    return;
                }
            }
        });
        let mut store = Self {
            factory: Factory::default(),
            gate: Gate::Connecting,
            is_offline: false,
            now: Utc::now(),
            section: Section::Channels,
            thread: None,
            opened_agent_id: None,
            thread_failure: None,
            delivery: None,
            jobs: None,
            wanted_delivery: None,
            wanted_task: None,
            wanted_act: None,
            discussion: None,
            wanted_words: None,
            triage: None,
            threads: None,
            aside: HashMap::new(),
            begun: HashSet::new(),
            client: None,
            calls: HashMap::new(),
            _clock: clock,
        };
        store.start(cx);
        store
    }

    /// A store that shows this factory, and never looks for a daemon.
    #[cfg(test)]
    pub fn showing(factory: Factory, section: Section, thread: ThreadKey) -> Self {
        Self {
            factory,
            gate: Gate::Connected,
            is_offline: false,
            now: Utc::now(),
            section,
            thread,
            opened_agent_id: None,
            thread_failure: None,
            delivery: None,
            jobs: None,
            wanted_delivery: None,
            wanted_task: None,
            wanted_act: None,
            discussion: None,
            wanted_words: None,
            triage: None,
            threads: None,
            aside: HashMap::new(),
            begun: HashSet::new(),
            client: None,
            calls: HashMap::new(),
            _clock: Task::ready(()),
        }
    }

    /// Looks for the daemon, then follows it; called again when the user retries after a failure.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.gate = Gate::Connecting;
        cx.notify();
        let (sender, receiver) = async_channel::unbounded();
        std::thread::spawn(move || follow_daemon(&sender));
        cx.spawn(async move |this, cx| {
            while let Ok(update) = receiver.recv().await {
                if this.update(cx, |this, cx| this.receive(update, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn receive(&mut self, update: StreamUpdate, cx: &mut Context<Self>) {
        match update {
            StreamUpdate::Client(client) => {
                self.client = Some(client);
                self.gate = Gate::Connected;
            }
            StreamUpdate::Failed(reason) => self.gate = Gate::Failed(reason),
            StreamUpdate::Lost => self.lose_connection(cx),
            StreamUpdate::Event(event) => {
                let is_snapshot = matches!(event.as_ref(), ServerEvent::Snapshot { .. });
                if let ServerEvent::Snapshot { snapshot } = event.as_ref() {
                    self.is_offline = false;
                    self.now = Utc::now();
                    self.show_language(snapshot.language, cx);
                }
                self.factory.apply(*event);
                // Deleted while it was shown, or gone while the connection was down.
                if let Some(id) = &self.thread
                    && self.factory.channel(id).is_none()
                {
                    self.thread = None;
                }
                if is_snapshot {
                    self.keep_seen_tasks(cx);
                    self.read_thread(self.thread.clone(), false, cx);
                    if let Some((_, id)) = self.discussion.clone() {
                        self.read_thread(Some(id), false, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    /// Whether Atlas said something in the main thread that the user did not read.
    pub fn is_main_unread(&self, cx: &App) -> bool {
        let read_at = Preferences::of(cx).main_read_at.as_deref();
        self.factory.unread_main(read_at).is_some()
    }

    /// The user has the end of the main thread under his eyes.
    pub fn read_main_thread(&mut self, cx: &mut Context<Self>) {
        let read_at = Preferences::of(cx).main_read_at.clone();
        let Some(at) = self.factory.unread_main(read_at.as_deref()).map(str::to_owned) else {
            return;
        };
        self.remember(cx, |preferences| preferences.main_read_at = Some(at));
    }

    /// Whether the messages of a thread are what the window shows.
    pub fn is_showing(&self, key: &ThreadKey) -> bool {
        let is_discussion = key.is_some() && self.discussion.as_ref().map(|(_, id)| id) == key.as_ref();
        if self.section == Section::Deliveries {
            return is_discussion;
        }
        matches!(self.section, Section::Channels | Section::Archives)
            && self.opened_agent_id.is_none()
            && self.thread == *key
    }

    /// When the last message the user read in a thread was written; none when he never read it.
    pub fn read_at<'a>(&self, key: &ThreadKey, cx: &'a App) -> Option<&'a str> {
        let preferences = Preferences::of(cx);
        match key {
            None => preferences.main_read_at.as_deref(),
            Some(id) => preferences.channels_read_at.get(id).map(String::as_str),
        }
    }

    /// The user has the end of a channel under his eyes.
    pub fn read_channel(&mut self, channel_id: &str, cx: &mut Context<Self>) {
        let key = Some(channel_id.to_owned());
        let last = self.factory.thread(&key).and_then(|thread| thread.messages.last());
        let Some(at) = last.map(|message| message.created_at.clone()) else {
            return;
        };
        if self.read_at(&key, cx) != Some(at.as_str()) {
            let id = channel_id.to_owned();
            self.remember(cx, |preferences| {
                preferences.channels_read_at.insert(id, at);
            });
        }
    }

    /// Whether Atlas wrote in the discussion of a merge request since the user last read it.
    pub fn is_discussion_unread(&self, delivery: &DeliveryView, cx: &App) -> bool {
        let Some(mark) = &delivery.discussion else {
            return false;
        };
        if !self.factory.is_unseen(channel, &Preferences::of(cx).seen_waits) {
            return;
        }
        if let Some(wait) = self.factory.wait_of(channel) {
            let id = channel_id.to_owned();
            self.remember(cx, |preferences| {
                preferences.seen_waits.insert(id, wait);
            });
        }
    }

    /// A channel that no longer waits is news again the next time it does.
    fn forget_ended_waits(&self, cx: &mut Context<Self>) {
        let is_ended = |id: &String| {
            let channel = self.factory.channels.iter().find(|channel| channel.id == *id);
            channel.is_none_or(|channel| !is_waiting(channel))
        };
        if Preferences::of(cx).seen_waits.keys().any(is_ended) {
            self.remember(cx, |preferences| preferences.seen_waits.retain(|id, _| !is_ended(id)));
        }
    }

    /// The user has a task on the sheet.
    pub fn see_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let seen = Preferences::of(cx).seen_tasks.as_ref();
        if seen.is_some_and(|seen| !seen.contains(id)) {
            self.remember(cx, |preferences| {
                preferences.seen_tasks.get_or_insert_default().insert(id.to_owned());
            });
        }
    }

    /// Starts from the tasks of the first list, and lets go of those that are no longer there.
    fn keep_seen_tasks(&self, cx: &mut Context<Self>) {
        let listed = || self.factory.tasks.iter().map(|task| task.id.clone()).collect();
        let kept: BTreeSet<String> = match &Preferences::of(cx).seen_tasks {
            None => listed(),
            Some(seen) => &listed() & seen,
        };
        if Preferences::of(cx).seen_tasks.as_ref() != Some(&kept) {
            self.remember(cx, |preferences| preferences.seen_tasks = Some(kept));
        }
    }

    /// Keeps what was read, of a real factory only.
    fn remember(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Preferences)) {
        if self.client.is_some() {
            Preferences::change(cx, change);
            cx.notify();
        }
    }

    /// Reads a thread, or the messages before the first one held of it.
    pub fn read_thread(&mut self, key: ThreadKey, is_older: bool, cx: &mut Context<Self>) {
        self.factory.hold_thread(key.clone());
        self.thread_failure = None;
        let mut path = key.as_ref().map_or_else(
            || routes::MAIN_THREAD.to_owned(),
            |id| routes::path(routes::CHANNEL_THREAD, &[id]),
        );
        if is_older && let Some(first) = self.factory.thread(&key).and_then(|thread| thread.messages.first()) {
            path = format!("{path}?before={}", routes::encoded(&first.id));
        }
        let answer = self.request(cx, move |client| client.get::<ThreadView>(&path));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(page) => this.factory.read_thread(&key, page, is_older),
                    Err(error) if this.thread == key => {
                        this.thread_failure = Some(error.message_or(tr!(
                            "Les messages n'ont pas pu être lus.",
                            "The messages could not be read."
                        )));
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_thread(&mut self, key: ThreadKey, cx: &mut Context<Self>) {
        self.opened_agent_id = None;
        if self.section != Section::Archives || key.is_none() {
            self.section = Section::Channels;
        }
        self.thread = key;
        if !self.factory.thread(&self.thread).is_some_and(|thread| thread.is_loaded) {
            self.read_thread(self.thread.clone(), false, cx);
        }
        cx.notify();
    }

    pub fn open_channel(&mut self, channel_id: &str, cx: &mut Context<Self>) {
        self.open_thread(Some(channel_id.to_owned()), cx);
    }

    pub fn show_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        self.opened_agent_id = None;
        if section == Section::Archives {
            self.read_archives(cx);
        }
        cx.notify();
    }

    /// Shows the deliveries, on the merge request at `url` when there is one.
    pub fn open_delivery(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        self.wanted_delivery = url;
        self.show_section(Section::Deliveries, cx);
    }

    /// Opens an address: a merge request Atlas follows is read here, everything else in the browser.
    pub fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        match self.factory.delivery_of(url) {
            Some(delivery) => {
                let url = delivery.url.clone();
                self.open_delivery(Some(url), cx);
            }
            None => cx.open_url(url),
        }
    }

    pub fn open_task(&mut self, id: String, cx: &mut Context<Self>) {
        self.wanted_task = Some(id);
        self.show_section(Section::Tasks, cx);
    }

    /// Opens a channel and begins something in it.
    pub fn begin_in_channel(&mut self, channel_id: &str, act: ChannelAct, cx: &mut Context<Self>) {
        self.wanted_act = Some((channel_id.to_owned(), act));
        self.open_channel(channel_id, cx);
    }

    /// Opens the discussion of a merge request, with these words in its field for the user to go on from.
    pub fn open_discussion(&mut self, delivery: &DeliveryView, words: Option<String>, cx: &mut Context<Self>) {
        self.wanted_words = words;
        if self.discussion.as_ref().is_some_and(|(url, _)| *url == delivery.url) {
            cx.notify();
            return;
        }
        let body =
            serde_json::json!({ "agentId": delivery.agent_id, "url": delivery.url, "headSha": delivery.head_sha });
        let (url, store) = (delivery.url.clone(), cx.weak_entity());
        self.act_then(
            format!("delivery:{url}"),
            cx,
            move |client| client.post_for::<DiscussionView>(routes::DELIVERY_DISCUSSION, &body),
            move |found, cx| {
                // Once the call is noted: this runs inside the update that ends it.
                cx.defer(move |cx| {
                    let _ = store.update(cx, |store, cx| {
                        store.discussion = Some((url, found.channel_id.clone()));
                        store.read_thread(Some(found.channel_id), false, cx);
                        cx.notify();
                    });
                });
            },
        );
    }

    pub fn close_discussion(&mut self, cx: &mut Context<Self>) {
        self.discussion = None;
        self.wanted_words = None;
        cx.notify();
    }

    /// Posts to a channel one of the calls that take no argument, under the key its view looks at.
    pub fn post_to_channel(&mut self, name: &str, route: &str, channel_id: &str, cx: &mut Context<Self>) {
        let path = routes::path(route, &[channel_id]);
        self.act(format!("{name}:{channel_id}"), cx, move |client| {
            client.post(&path, None)
        });
    }

    /// Reads who a delivery is given to and its labels, unless they are already there.
    /// Where what is read of a delivery is put aside; those that are merged by now are dropped.
    fn aside(&mut self, url: &str) -> &mut Aside {
        let deliveries = &self.factory.deliveries;
        self.aside
            .retain(|url, _| deliveries.iter().any(|delivery| delivery.url == *url));
        self.aside.entry(url.to_owned()).or_default()
    }

    /// Has the people and the labels read again, those that are known staying in sight.
    pub fn forget_triage(&mut self) {
        if let Some(ReadTriage {
            url,
            triage: Some(Ok(triage)),
        }) = self.triage.take()
        {
            self.aside(&url).triage = Some(triage);
        }
    }

    fn put_jobs_aside(&mut self) {
        if let Some(read) = self.jobs.take()
            && let Some(Ok(jobs)) = read.jobs
        {
            self.aside(&read.url).jobs = Some((read.head_sha, jobs));
        }
    }

    pub fn read_triage(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        if self.triage.as_ref().is_some_and(|read| read.url == delivery.url) {
            return;
        }
        self.forget_triage();
        let url = delivery.url.clone();
        let known = self.aside.get(&url).and_then(|aside| aside.triage.clone());
        self.triage = Some(ReadTriage {
            url: url.clone(),
            triage: known.map(Ok),
        });
        let path = format!(
            "{}?agentId={}&url={}",
            routes::DELIVERY_TRIAGE,
            routes::encoded(&delivery.agent_id),
            routes::encoded(&url)
        );
        let answer = self.request(cx, move |client| client.get::<TriageView>(&path));
        cx.spawn(async move |this, cx| {
            let triage = answer.await.map_err(|error| {
                error.message_or(tr!(
                    "Les personnes et les labels n'ont pas pu être lus.",
                    "The people and the labels could not be read."
                ))
            });
            let _ = this.update(cx, |this, cx| this.show_triage(&url, triage, cx));
        })
        .detach();
    }

    fn show_triage(&mut self, url: &str, triage: Result<TriageView, String>, cx: &mut Context<Self>) {
        // Another one may be on the sheet by now.
        if let Some(read) = self.triage.as_mut().filter(|read| read.url == url) {
            read.triage = Some(triage);
            cx.notify();
        }
    }

    /// Gives a field of a delivery these names, and only them.
    pub fn set_triage(
        &mut self,
        delivery: &DeliveryView,
        field: TriageField,
        names: &[String],
        cx: &mut Context<Self>,
    ) {
        let (url, key) = (delivery.url.clone(), triage_key(&delivery.url));
        if self.is_pending(&key) {
            return;
        }
        self.calls.insert(key.clone(), Call::Pending);
        cx.notify();
        let body = serde_json::json!({ "agentId": delivery.agent_id, "url": url,
            "headSha": delivery.head_sha, "field": field, "names": names });
        let answer = self.request(cx, move |client| {
            client.post_for::<TriageView>(routes::DELIVERY_TRIAGE, &body)
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let call = match answer {
                    Ok(triage) => {
                        this.show_triage(&url, Ok(triage), cx);
                        Call::Done
                    }
                    Err(error) => Call::Failed(error),
                };
                this.calls.insert(key, call);
                cx.notify();
            });
        })
        .detach();
    }

    fn read_archives(&self, cx: &Context<Self>) {
        let answer = self.request(cx, |client| client.get::<Vec<ChannelView>>(routes::ARCHIVED_CHANNELS));
        cx.spawn(async move |this, cx| {
            if let Ok(channels) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.factory.archived_channels = channels.into_iter().map(Arc::new).collect();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Opens a new channel and shows it.
    pub fn create_channel(&mut self, cx: &mut Context<Self>) {
        const KEY: &str = "new-channel";
        if self.is_pending(KEY) {
            return;
        }
        self.calls.insert(KEY.to_owned(), Call::Pending);
        let answer = self.request(cx, |client| {
            client.post_for::<CreatedChannel>(routes::CHANNELS, &serde_json::json!({}))
        });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(created) => {
                        this.calls.insert(KEY.to_owned(), Call::Done);
                        this.begun.insert(created.id.clone());
                        this.open_channel(&created.id, cx);
                    }
                    Err(error) => {
                        this.calls.insert(KEY.to_owned(), Call::Failed(error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Keeps a channel the user opened, now that he did something with it.
    pub fn keep_channel(&mut self, key: &ThreadKey) {
        if let Some(id) = key {
            self.begun.remove(id);
        }
    }

    /// Whether the user opened that channel for nothing: no word, no agent, no name given.
    pub fn is_blank_channel(&self, id: &str) -> bool {
        // What is said in a thread that was never read is not known here.
        let is_silent =
            |thread: &ThreadData| thread.is_loaded && thread.messages.is_empty() && thread.launches.is_empty();
        self.begun.contains(id)
            && self.factory.channel(id).is_some_and(|channel| channel.agent_count == 0)
            && self.factory.thread(&Some(id.to_owned())).is_some_and(is_silent)
            && self.factory.open_cards(id).next().is_none()
    }

    /// Deletes a channel that holds nothing, without a word.
    pub fn discard_channel(&mut self, id: &str, cx: &mut Context<Self>) {
        self.begun.remove(id);
        let path = routes::path(routes::CHANNEL, &[id]);
        self.act(format!("discard:{id}"), cx, move |client| client.delete(&path));
    }

    /// Changes a setting for everywhere. The daemon sends the settings back once it is kept.
    pub fn set_setting(&mut self, key: &'static str, value: impl Into<String>, cx: &mut Context<Self>) {
        let value = value.into();
        self.act(format!("setting:{key}"), cx, move |client| {
            client.set_setting(key, &value)
        });
    }

    pub fn set_onboarding(&mut self, step: OnboardingStep, cx: &mut Context<Self>) {
        self.act("onboarding", cx, move |client| client.set_onboarding(step));
    }

    pub fn show_language(&mut self, language: atlas_i18n::Language, cx: &mut Context<Self>) {
        if Preferences::of(cx).language != Some(language) {
            Preferences::change(cx, |preferences| preferences.language = Some(language));
        }
        if language != atlas_i18n::current() {
            speak(language, cx);
            cx.emit(LanguageChanged);
            cx.refresh_windows();
        }
    }

    fn lose_connection(&mut self, cx: &mut Context<Self>) {
        if !self.factory.is_connected {
            return;
        }
        self.factory.is_connected = false;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OFFLINE_NOTICE_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if !this.factory.is_connected {
                    this.is_offline = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_agent(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        self.opened_agent_id = Some(agent_id.to_owned());
        cx.notify();
    }

    pub fn back_to_thread(&mut self, cx: &mut Context<Self>) {
        self.opened_agent_id = None;
        cx.notify();
    }

    /// The agent whose session is open; none once it has left the factory.
    pub fn opened_agent(&self) -> Option<&Arc<AgentView>> {
        self.factory.agent(self.opened_agent_id.as_deref()?)
    }

    pub fn client(&self) -> Option<DaemonClient> {
        self.client.clone()
    }

    /// Runs a call to the daemon away from the interface.
    pub fn request<T: Send + 'static>(
        &self,
        cx: &gpui_kit::App,
        call: impl FnOnce(&DaemonClient) -> Result<T, ApiError> + Send + 'static,
    ) -> Task<Result<T, ApiError>> {
        let client = self.client();
        cx.background_spawn(async move { call(&client.ok_or(ApiError::Unreachable)?) })
    }

    /// Reads the changes of a delivery, unless they are those already read.
    pub fn read_delivery(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let review = delivery.assigned.as_ref().map(|assigned| assigned.review);
        let (url, head_sha) = (delivery.url.clone(), delivery.head_sha.clone());
        let (pipeline, findings_state) = (delivery.pipeline, delivery.findings_state);
        let is_same_commit = move |read: &ReadDelivery| read.url == url && read.head_sha == head_sha;
        let is_same = move |read: &ReadDelivery| {
            is_same_commit(read)
                && (read.review, read.findings_state, read.pipeline) == (review, findings_state, pipeline)
        };
        if self.delivery.as_ref().is_some_and(&is_same) {
            return;
        }
        // The same changes stay on the sheet while what goes with them is read again.
        if let Some(read) = self.delivery.take()
            && let Some(Ok(detail)) = read.detail
        {
            self.aside(&read.url).detail = Some((read.head_sha, detail));
        }
        let known = self.aside.get(&delivery.url).and_then(|aside| aside.detail.clone());
        let known = known.filter(|(head_sha, _)| *head_sha == delivery.head_sha);
        self.delivery = Some(ReadDelivery {
            url: delivery.url.clone(),
            head_sha: delivery.head_sha.clone(),
            review,
            findings_state,
            pipeline,
            detail: known.map(|(_, detail)| Ok(detail)),
        });
        let path = format!(
            "{}?agentId={}&url={}",
            routes::DELIVERIES,
            routes::encoded(&delivery.agent_id),
            routes::encoded(&delivery.url)
        );
        let answer = self.request(cx, move |client| client.get::<DeliveryDetail>(&path));
        cx.spawn(async move |this, cx| {
            let detail = answer.await.map(Arc::new).map_err(|error| {
                error.message_or(tr!(
                    "Les changements n'ont pas pu être lus.",
                    "The changes could not be read."
                ))
            });
            let _ = this.update(cx, |this, cx| {
                // Another one may be shown by now.
                if let Some(read) = this.delivery.as_mut().filter(|read| is_same(read)) {
                    // What was read before is worth more than a forge that does not answer.
                    if detail.is_ok() || !matches!(read.detail, Some(Ok(_))) {
                        read.detail = Some(detail);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Follows the jobs of the delivery on the sheet, until it leaves it.
    pub fn follow_jobs(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let is_same = |read: &ReadJobs| {
            read.url == delivery.url && read.head_sha == delivery.head_sha && read.pipeline == delivery.pipeline
        };
        if self.jobs.as_ref().is_some_and(is_same) {
            return;
        }
        self.put_jobs_aside();
        let known = self.aside.get(&delivery.url).and_then(|aside| aside.jobs.clone());
        let known = known.filter(|(head_sha, _)| *head_sha == delivery.head_sha);
        let path = format!(
            "{}?agentId={}&url={}",
            routes::DELIVERY_PIPELINE,
            routes::encoded(&delivery.agent_id),
            routes::encoded(&delivery.url)
        );
        // Dropped with what it reads, as soon as another delivery is shown.
        let reading = cx.spawn(async move |this, cx| {
            loop {
                let path = path.clone();
                let asked = this.update(cx, |this, cx| {
                    this.request(cx, move |client| client.get::<Vec<JobView>>(&path))
                });
                let Ok(asked) = asked else { return };
                let answer = asked.await;
                let wait = match &answer {
                    // A forge takes a moment to start the pipeline of what was just pushed.
                    Ok(jobs) if jobs.is_empty() || jobs.iter().any(|job| job.state.is_going()) => RUNNING_JOBS_INTERVAL,
                    _ => ENDED_JOBS_INTERVAL,
                };
                let jobs = answer.map_err(|error| {
                    error.message_or(tr!(
                        "La pipeline n'a pas pu être lue.",
                        "The pipeline could not be read."
                    ))
                });
                let shown = this.update(cx, |this, cx| {
                    if let Some(read) = &mut this.jobs
                        && (jobs.is_ok() || !matches!(read.jobs, Some(Ok(_))))
                    {
                        read.jobs = Some(jobs);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(wait).await;
                let is_shown = this.update(cx, |this, _| {
                    let is_shown = this.section == Section::Deliveries;
                    if !is_shown {
                        // Read afresh when the user comes back.
                        this.put_jobs_aside();
                    }
                    is_shown
                });
                if !is_shown.unwrap_or(false) {
                    return;
                }
            }
        });
        self.jobs = Some(ReadJobs {
            url: delivery.url.clone(),
            head_sha: delivery.head_sha.clone(),
            pipeline: delivery.pipeline,
            jobs: known.map(|(_, jobs)| Ok(jobs)),
            _reading: reading,
        });
    }

    fn put_threads_aside(&mut self) {
        if let Some(read) = self.threads.take()
            && let Some(Ok(threads)) = read.threads
        {
            self.aside(&read.url).threads = Some(threads);
        }
    }

    /// Follows the open comments of the delivery on the sheet, until it leaves it.
    pub fn follow_threads(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        if self.threads.as_ref().is_some_and(|read| read.url == delivery.url) {
            return;
        }
        self.put_threads_aside();
        let known = self.aside.get(&delivery.url).and_then(|aside| aside.threads.clone());
        self.look_at_threads(delivery, known.map(Ok), Duration::ZERO, cx);
    }

    /// Shows these comments, then reads them after `wait` and again from time to time.
    fn look_at_threads(
        &mut self,
        delivery: &DeliveryView,
        known: Option<Result<Arc<Vec<ReviewThreadView>>, String>>,
        wait: Duration,
        cx: &mut Context<Self>,
    ) {
        let path = format!(
            "{}?agentId={}&url={}",
            routes::DELIVERY_THREADS,
            routes::encoded(&delivery.agent_id),
            routes::encoded(&delivery.url)
        );
        // Dropped with what it reads, as soon as another delivery is shown or a comment is answered.
        let reading = cx.spawn(async move |this, cx| {
            let mut wait = wait;
            loop {
                if !wait.is_zero() {
                    cx.background_executor().timer(wait).await;
                }
                wait = THREADS_INTERVAL;
                let path = path.clone();
                let asked = this.update(cx, |this, cx| {
                    if this.section != Section::Deliveries {
                        // Read afresh when the user comes back.
                        this.put_threads_aside();
                        return None;
                    }
                    Some(this.request(cx, move |client| client.get::<Vec<ReviewThreadView>>(&path)))
                });
                let Ok(Some(asked)) = asked else { return };
                let threads = asked.await.map(Arc::new).map_err(|error| {
                    error.message_or(tr!(
                        "Les commentaires n'ont pas pu être lus.",
                        "The comments could not be read."
                    ))
                });
                let shown = this.update(cx, |this, cx| {
                    if let Some(read) = &mut this.threads
                        && (threads.is_ok() || !matches!(read.threads, Some(Ok(_))))
                    {
                        read.threads = Some(threads);
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
        });
        self.threads = Some(ReadThreads {
            url: delivery.url.clone(),
            threads: known,
            _reading: reading,
        });
    }

    /// Answers a thread of comments on the forge, resolves it, or both.
    pub fn answer_thread(
        &mut self,
        delivery: &DeliveryView,
        thread_id: &str,
        text: &str,
        is_resolved: bool,
        cx: &mut Context<Self>,
    ) {
        let body = serde_json::json!({ "agentId": delivery.agent_id, "url": delivery.url,
            "headSha": delivery.head_sha, "threadId": thread_id, "text": text, "isResolved": is_resolved });
        let (delivery, store) = (delivery.clone(), cx.weak_entity());
        self.act_then(
            thread_key(thread_id),
            cx,
            move |client| client.post_for::<Vec<ReviewThreadView>>(routes::DELIVERY_THREADS, &body),
            move |left, cx| {
                // Once the call is noted: this runs inside the update that ends it.
                cx.defer(move |cx| {
                    let _ = store.update(cx, |store, cx| {
                        // Another one may be on the sheet by now.
                        if store.threads.as_ref().is_some_and(|read| read.url == delivery.url) {
                            store.look_at_threads(&delivery, Some(Ok(Arc::new(left))), THREADS_INTERVAL, cx);
                        }
                        cx.notify();
                    });
                });
            },
        );
    }

    /// Runs the call behind a button and remembers, under `key`, where it stands. A second click
    /// while it runs would be refused by the daemon, and read as a failure of the first.
    pub fn act(
        &mut self,
        key: impl Into<String>,
        cx: &mut Context<Self>,
        call: impl FnOnce(&DaemonClient) -> Result<(), ApiError> + Send + 'static,
    ) {
        self.act_then(key, cx, call, |(), _| ());
    }

    /// As `act`, for a call whose answer is to be used.
    pub fn act_then<T: Send + 'static>(
        &mut self,
        key: impl Into<String>,
        cx: &mut Context<Self>,
        call: impl FnOnce(&DaemonClient) -> Result<T, ApiError> + Send + 'static,
        then: impl FnOnce(T, &mut Context<Self>) + 'static,
    ) {
        let key = key.into();
        if self.calls.get(&key) == Some(&Call::Pending) {
            return;
        }
        self.calls.insert(key.clone(), Call::Pending);
        cx.notify();
        let answer = self.request(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                let call = match answer {
                    Ok(answer) => {
                        then(answer, cx);
                        Call::Done
                    }
                    Err(error) => Call::Failed(error),
                };
                this.calls.insert(key, call);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn call(&self, key: &str) -> Option<&Call> {
        self.calls.get(key)
    }

    pub fn is_pending(&self, key: &str) -> bool {
        self.calls.get(key) == Some(&Call::Pending)
    }

    /// Why the call under `key` failed, in the words of the daemon or in `fallback`.
    pub fn failure(&self, key: &str, fallback: String) -> Option<String> {
        match self.calls.get(key) {
            Some(Call::Failed(error)) => Some(error.clone().message_or(fallback)),
            _ => None,
        }
    }
}

/// Milliseconds since the client started: the clock of everything that moves.
/// Sets the language of every text, the components and the menus of the toolkit's fields included.
pub fn speak(language: atlas_i18n::Language, cx: &mut App) {
    atlas_i18n::set_current(language);
    gpui_kit::component::set_locale(language.as_str());
    crate::theme::reword(cx);
}

pub fn animation_now() -> f64 {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    // Never zero: the clouds read zero as "not drawn yet".
    START.elapsed().as_secs_f64() * 1000.0 + 1.0
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::factory::tests::{event, loaded, message_json, page_json};

    #[test]
    fn retries_are_further_and_further_apart_up_to_a_limit() {
        assert_eq!(retry_delay(0), Duration::from_millis(500));
        assert_eq!(retry_delay(2), Duration::from_secs(2));
        assert_eq!(retry_delay(40), MAX_RETRY_DELAY);
    }

    #[test]
    fn only_a_channel_opened_for_nothing_may_go_without_asking() {
        let key = Some("c2".to_owned());
        let mut store = Store::showing(loaded(), Section::Channels, None);
        store.begun.insert("c2".to_owned());
        assert!(!store.is_blank_channel("c2"), "its thread was not read");
        store.factory.read_thread(&key, page_json(&[], &[]), false);
        assert!(store.is_blank_channel("c2"));
        store.keep_channel(&key);
        assert!(!store.is_blank_channel("c2"), "a message is on its way");

        store.begun.insert("c2".to_owned());
        store.factory.apply(event(
            json!({ "type": "message", "message": message_json("m", "Bonjour", Some("c2")) }),
        ));
        assert!(!store.is_blank_channel("c2"), "something was said in it");
    }
}
