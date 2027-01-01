// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a channel is told in a line: its icon, its state in words and the colour of that state.

use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::Hsla;

use crate::factory::Factory;
use crate::format;
use crate::model::{ChannelState, ChannelView, LaunchCondition};
use crate::theme::Palette;

pub fn icon(channel: &ChannelView) -> IconName {
    match channel.state {
        ChannelState::Blocked => IconName::Warning,
        ChannelState::Plan | ChannelState::Report => IconName::File,
        ChannelState::Planned | ChannelState::Answered => IconName::Clock,
        ChannelState::Ready => IconName::Merge,
        ChannelState::Done | ChannelState::Merged => IconName::Check,
        _ => IconName::Components,
    }
}

/// The name of the main thread, everywhere it is shown.
pub fn main_title() -> String {
    tr!("Atlas - Fil principal", "Atlas - Main thread")
}

/// What the main thread says of itself: what calls for the user, never what the agents are doing.
pub fn main_note(factory: &Factory) -> String {
    match factory.waiting_channels().count() {
        0 => tr!("Tout est à jour", "All caught up"),
        1 => tr!("1 channel vous attend", "1 channel waits for you"),
        count => tr!("{count} channels vous attendent", "{count} channels wait for you"),
    }
}

/// The name of a channel, or what stands for it until the discussion gives it one.
pub fn title(channel: &ChannelView) -> String {
    if channel.title.trim().is_empty() {
        tr!("Nouveau channel", "New channel")
    } else {
        channel.title.clone()
    }
}

/// Whether the channel has no name yet, and one is on its way.
pub fn is_being_named(channel: &ChannelView, factory: &Factory) -> bool {
    channel.title.trim().is_empty() && (channel.is_naming || factory.is_busy(&Some(channel.id.clone())))
}

/// The state of a channel, with what its own session is doing when no agent of it is at work.
pub fn live_state(channel: &ChannelView, factory: &Factory) -> String {
    let is_busy = channel.is_naming || factory.is_busy(&Some(channel.id.clone()));
    if channel.state == ChannelState::Quiet && is_busy {
        tr!("Réflexion en cours", "Thinking")
    } else {
        state(channel)
    }
}

/// The states a list can be narrowed to, those that wait for the user first.
pub const STATES: [ChannelState; 11] = [
    ChannelState::Question,
    ChannelState::Plan,
    ChannelState::Blocked,
    ChannelState::Report,
    ChannelState::Ready,
    ChannelState::Working,
    ChannelState::Planned,
    ChannelState::Answered,
    ChannelState::Quiet,
    ChannelState::Done,
    ChannelState::Merged,
];

pub fn state_name(state: ChannelState) -> String {
    match state {
        ChannelState::Question => tr!("Réponse attendue", "Waiting for your answer"),
        ChannelState::Plan => tr!("Dossier à valider", "Plan to approve"),
        ChannelState::Blocked => tr!("Bloqué", "Blocked"),
        ChannelState::Report => tr!("Attend votre retour", "Waits for your feedback"),
        ChannelState::Ready => tr!("Prêt à relire", "Ready to review"),
        ChannelState::Answered => tr!("Attend son auteur", "Waits for its author"),
        ChannelState::Done => tr!("Terminé", "Done"),
        ChannelState::Merged => tr!("Mergé", "Merged"),
        ChannelState::Quiet => tr!("Rien en cours", "Nothing under way"),
        ChannelState::Working => tr!("En cours", "In progress"),
        ChannelState::Planned => tr!("Programmé", "Planned"),
    }
}

pub fn state(channel: &ChannelView) -> String {
    match (channel.state, channel.agent_count, channel.state_detail.as_deref()) {
        (ChannelState::Working, 2.., _) => tr!("{} agents au travail", "{} agents at work", channel.agent_count),
        (ChannelState::Working, _, Some(step)) => tr!("{step} en cours", "{step} in progress"),
        (ChannelState::Planned, _, Some(awaited)) => tr!("Attend {awaited}", "Waits for {awaited}"),
        (state, ..) => state_name(state),
    }
}

pub fn tone(state: ChannelState, palette: &Palette) -> Hsla {
    match state {
        ChannelState::Question | ChannelState::Plan | ChannelState::Report => palette.waiting_text,
        ChannelState::Blocked => palette.blocked_text,
        ChannelState::Ready => palette.success_text,
        ChannelState::Working
        | ChannelState::Planned
        | ChannelState::Quiet
        | ChannelState::Answered
        | ChannelState::Done
        | ChannelState::Merged => palette.muted_foreground,
    }
}

pub fn condition(condition: &LaunchCondition) -> String {
    match condition {
        LaunchCondition::AgentMerged { label, .. } => tr!("le merge de {label}", "the merge of {label}"),
        LaunchCondition::MergeRequestMerged { url } => tr!("le merge de {url}", "the merge of {url}"),
        LaunchCondition::Date { at } => format::date_time(at),
        LaunchCondition::Check { about, .. } => about.clone(),
    }
}
