// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The state every view reads: the factory as the daemon tells it, the connection, and the calls in flight.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_channel::Sender;
use chrono::{DateTime, Utc};
use gpui_kit::{App, AppContext as _, Context, EventEmitter, Task};

use crate::client::{ApiError, DaemonClient};
use crate::connection;
use crate::factory::Factory;
use crate::model::{AgentStatus, AgentView, ServerEvent};
use crate::preferences::Preferences;

const MAX_RETRY_DELAY: Duration = Duration::from_secs(10);
const FIRST_RETRY_DELAY: Duration = Duration::from_millis(500);
/// Failed attempts after which the daemon itself is looked for again, and started if it is gone.
const ATTEMPTS_BEFORE_RESTART: u32 = 3;
/// A short cut, such as a daemon restarting, is not worth a notice.
const OFFLINE_NOTICE_DELAY: Duration = Duration::from_millis(1500);
/// Elapsed times are shown in minutes.
const CLOCK_INTERVAL: Duration = Duration::from_secs(15);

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

enum StreamUpdate {
    Client(DaemonClient),
    Event(Box<ServerEvent>),
    Lost,
    Failed(String),
}

pub struct LanguageChanged;

pub struct Store {
    pub factory: Factory,
    pub gate: Gate,
    pub is_offline: bool,
    pub now: DateTime<Utc>,
    /// The agent whose session is shown in place of the board.
    pub opened_agent_id: Option<String>,
    /// The only status the board brings out, None for all of them.
    pub filter: Option<AgentStatus>,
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
            opened_agent_id: None,
            filter: None,
            client: None,
            calls: HashMap::new(),
            _clock: clock,
        };
        store.start(cx);
        store
    }

    /// Looks for the daemon, then follows it; called again when the master retries after a failure.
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
                if let ServerEvent::Snapshot { snapshot } = event.as_ref() {
                    self.is_offline = false;
                    self.now = Utc::now();
                    self.show_language(snapshot.language, cx);
                }
                self.factory.apply(*event);
            }
        }
        cx.notify();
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

    pub fn back_to_board(&mut self, cx: &mut Context<Self>) {
        self.opened_agent_id = None;
        cx.notify();
    }

    /// The agent whose session is open; none once it has left the board.
    pub fn opened_agent(&self) -> Option<&Arc<AgentView>> {
        self.factory.agent(self.opened_agent_id.as_deref()?)
    }

    pub fn set_filter(&mut self, filter: Option<AgentStatus>, cx: &mut Context<Self>) {
        self.filter = filter;
        cx.notify();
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

    /// Runs the call behind a button and remembers, under `key`, where it stands. A second click
    /// while it runs would be refused by the daemon, and read as a failure of the first.
    pub fn act(
        &mut self,
        key: impl Into<String>,
        cx: &mut Context<Self>,
        call: impl FnOnce(&DaemonClient) -> Result<(), ApiError> + Send + 'static,
    ) {
        let key = key.into();
        if self.calls.get(&key) == Some(&Call::Pending) {
            return;
        }
        self.calls.insert(key.clone(), Call::Pending);
        cx.notify();
        let answer = self.request(cx, call);
        cx.spawn(async move |this, cx| {
            let call = match answer.await {
                Ok(()) => Call::Done,
                Err(error) => Call::Failed(error),
            };
            let _ = this.update(cx, |this, cx| {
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
    use super::*;

    #[test]
    fn retries_are_further_and_further_apart_up_to_a_limit() {
        assert_eq!(retry_delay(0), Duration::from_millis(500));
        assert_eq!(retry_delay(2), Duration::from_secs(2));
        assert_eq!(retry_delay(40), MAX_RETRY_DELAY);
    }
}
