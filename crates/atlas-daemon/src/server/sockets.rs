// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The two WebSockets of the daemon: the events of the factory and the terminal of an agent.

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use tokio::sync::broadcast::error::RecvError;

use crate::contract::{ServerEvent, TerminalClientEvent, TerminalServerEvent};
use crate::error::Result;
use crate::language::tr;
use crate::service::{AgentService, Event, TerminalEvent};
use crate::store::to_agent_view;

use super::{AppState, ServerDeps, snapshot};

/// Resets the terminal of the page before its screen is drawn again from scratch.
const TERMINAL_RESET: &str = "\u{1b}c";

async fn send_json(socket: &mut WebSocket, event: &impl serde::Serialize) -> bool {
    match serde_json::to_string(event) {
        Ok(text) => socket.send(Message::Text(text.into())).await.is_ok(),
        Err(_) => false,
    }
}

/// What a client is sent for an event; none for one it does not hear of as such.
pub(super) fn to_server_event(event: Event, service: &AgentService) -> Result<Option<ServerEvent>> {
    Ok(Some(match event {
        // Told with a whole snapshot, which carries the language, the catalogue and the projects.
        Event::Language | Event::Catalogue | Event::Projects => return Ok(None),
        // An archived agent left the board: its last update must not bring it back.
        Event::Agent(agent) if agent.archived_at.is_some() => return Ok(None),
        Event::Agent(agent) => ServerEvent::Agent {
            agent: Box::new(to_agent_view(&agent, &service.catalogue())),
        },
        Event::Archived(agent_id) => ServerEvent::Archived { agent_id },
        Event::Message(message) => ServerEvent::Message { message },
        Event::Activity(activity) => ServerEvent::Activity { activity },
        Event::Channel(channel) => ServerEvent::Channel {
            channel,
            archived_count: service.archived_channel_count()?,
        },
        Event::ChannelRemoved(channel_id) => ServerEvent::ChannelRemoved {
            channel_id,
            archived_count: service.archived_channel_count()?,
        },
        Event::Card(card) => ServerEvent::Card { card },
        Event::Notes {
            channel_id,
            decisions,
            launches,
        } => ServerEvent::Notes {
            channel_id,
            decisions,
            launches,
        },
        Event::Task(task) => ServerEvent::Task { task },
        Event::Habits => ServerEvent::Habits {
            habits: service.habit_views()?,
        },
        Event::Quota => ServerEvent::Quota {
            quota: service.quota_view()?,
        },
        Event::Deliveries => ServerEvent::Deliveries {
            deliveries: service.delivery_views()?,
            approval_record: service.approval_record()?,
        },
        Event::Settings => ServerEvent::Settings {
            settings: service.setting_views()?,
        },
        Event::Onboarding(step) => ServerEvent::Onboarding { step },
        Event::Withdrawn(message_ids) => ServerEvent::MessagesRemoved { message_ids },
        Event::KeepingAwake(is_keeping_awake) => ServerEvent::KeepingAwake { is_keeping_awake },
        Event::Reset => ServerEvent::Reset,
    }))
}

async fn send_snapshot(socket: &mut WebSocket, state: &ServerDeps) -> bool {
    match snapshot(state) {
        Ok(snapshot) => {
            send_json(
                socket,
                &ServerEvent::Snapshot {
                    snapshot: Box::new(snapshot),
                },
            )
            .await
        }
        Err(error) => {
            tracing::error!(
                "{}",
                tr!(
                    "état de l'usine illisible : {error}",
                    "state of the factory unreadable: {error}"
                )
            );
            false
        }
    }
}

async fn factory_socket(mut socket: WebSocket, state: AppState) {
    let mut events = state.service.subscribe();
    if !send_snapshot(&mut socket, &state).await {
        return;
    }
    loop {
        tokio::select! {
            event = events.recv() => {
                let is_sent = match event {
                    Ok(Event::Language | Event::Catalogue | Event::Projects) => send_snapshot(&mut socket, &state).await,
                    Ok(event) => match to_server_event(event, &state.service) {
                        Ok(Some(event)) => send_json(&mut socket, &event).await,
                        Ok(None) => true,
                        Err(error) => {
                            tracing::error!("{error}");
                            true
                        }
                    },
                    // Too slow to follow: the whole state replaces what was missed.
                    Err(RecvError::Lagged(_)) => send_snapshot(&mut socket, &state).await,
                    Err(RecvError::Closed) => false,
                };
                if !is_sent {
                    return;
                }
            }
            received = socket.recv() => {
                if !matches!(received, Some(Ok(_))) {
                    return;
                }
            }
        }
    }
}

pub(super) async fn open_factory_socket(State(state): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| factory_socket(socket, state))
}

async fn terminal_socket(mut socket: WebSocket, state: AppState, agent_id: String) {
    let service = &state.service;
    if !service.has_live_session(&agent_id) {
        send_json(&mut socket, &TerminalServerEvent::Exit { code: None }).await;
        return;
    }
    // The client gives its size first: the session's terminal takes it, then the screen is sent as it
    // stands at that size, followed by what the session prints from then on.
    let mut output: Option<tokio::sync::broadcast::Receiver<TerminalEvent>> = None;
    let mut exits = service.subscribe_terminal();
    loop {
        tokio::select! {
            received = socket.recv() => {
                let Some(Ok(message)) = received else {
                    return;
                };
                let Message::Text(text) = message else {
                    continue;
                };
                match serde_json::from_str::<TerminalClientEvent>(text.as_str()) {
                    Ok(TerminalClientEvent::Input { data }) => service.write_to_terminal(&agent_id, &data),
                    Ok(TerminalClientEvent::Resize { cols, rows }) if cols > 0 && rows > 0 => {
                        service.resize_terminal(&agent_id, cols, rows);
                        if output.is_none() && let Some((screen, receiver)) = service.attach_terminal(&agent_id) {
                            if !screen.is_empty() && !send_json(&mut socket, &TerminalServerEvent::Output { data: screen }).await {
                                return;
                            }
                            output = Some(receiver);
                        }
                    }
                    _ => {}
                }
            }
            event = async {
                match output.as_mut() {
                    Some(output) => output.recv().await,
                    None => exits.recv().await,
                }
            } => {
                let is_attached = output.is_some();
                let to_send = match event {
                    Ok(TerminalEvent::Output { agent_id: source, data }) if source == agent_id && is_attached => {
                        Some(TerminalServerEvent::Output { data })
                    }
                    Ok(TerminalEvent::Exit { agent_id: source, code }) if source == agent_id => Some(TerminalServerEvent::Exit { code }),
                    Ok(_) => None,
                    // Too slow to follow, and the exit may be among what was missed.
                    Err(RecvError::Lagged(_)) if !service.has_live_session(&agent_id) => {
                        Some(TerminalServerEvent::Exit { code: None })
                    }
                    // Too slow to follow: the screen is drawn again as it stands.
                    Err(RecvError::Lagged(_)) => match service.attach_terminal(&agent_id).filter(|_| is_attached) {
                        Some((screen, receiver)) => {
                            output = Some(receiver);
                            Some(TerminalServerEvent::Output { data: format!("{TERMINAL_RESET}{screen}") })
                        }
                        None => None,
                    },
                    Err(RecvError::Closed) => return,
                };
                if let Some(event) = to_send && !send_json(&mut socket, &event).await {
                    return;
                }
            }
        }
    }
}

pub(super) async fn open_terminal_socket(
    State(state): State<AppState>,
    Path(agent_id): Path<String>,
    upgrade: WebSocketUpgrade,
) -> Response {
    upgrade.on_upgrade(move |socket| terminal_socket(socket, state, agent_id))
}
