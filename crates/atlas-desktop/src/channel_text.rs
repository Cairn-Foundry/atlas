// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a channel is told in a line: its icon, its state in words and the colour of that state.

use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::Hsla;

use crate::factory::Factory;
use crate::format;
use crate::model::{ChannelKind, ChannelState, ChannelView, LaunchCondition};
use crate::theme::Palette;

pub fn icon(channel: &ChannelView) -> IconName {
    match (channel.kind, channel.state) {
        (ChannelKind::Upkeep, _) => IconName::Sliders,
        (_, ChannelState::Blocked) => IconName::Warning,
        (_, ChannelState::Plan) => IconName::File,
        (_, ChannelState::Planned) => IconName::Clock,
        (_, ChannelState::Ready) => IconName::Merge,
        (_, ChannelState::Merged) => IconName::Check,
        _ => IconName::Components,
    }
}

/// The name of the main thread, everywhere it is shown.
pub fn main_title() -> String {
    tr!("Atlas - Fil principal", "Atlas - Main thread")
}

/// What the main thread says of itself: what calls for the master, never what the agents are doing.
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

pub fn state(channel: &ChannelView) -> String {
    let detail = channel.state_detail.as_deref();
    match channel.state {
        ChannelState::Question => tr!("Réponse attendue", "Waiting for your answer"),
        ChannelState::Plan => tr!("Dossier à valider", "Plan to approve"),
        ChannelState::Blocked => tr!("Bloqué", "Blocked"),
        ChannelState::Ready => tr!("Prêt à relire", "Ready to review"),
        ChannelState::Merged => tr!("Mergé", "Merged"),
        ChannelState::Quiet => tr!("Rien en cours", "Nothing under way"),
        ChannelState::Working => match (channel.agent_count, detail) {
            (2.., _) => tr!("{} agents au travail", "{} agents at work", channel.agent_count),
            (_, Some(step)) => tr!("{step} en cours", "{step} in progress"),
            _ => tr!("En cours", "In progress"),
        },
        ChannelState::Planned => match detail {
            Some(awaited) => tr!("Attend {awaited}", "Waits for {awaited}"),
            None => tr!("Programmé", "Planned"),
        },
    }
}

pub fn tone(state: ChannelState, palette: &Palette) -> Hsla {
    match state {
        ChannelState::Question | ChannelState::Plan => palette.waiting_text,
        ChannelState::Blocked => palette.blocked_text,
        ChannelState::Ready => palette.success_text,
        ChannelState::Working | ChannelState::Planned | ChannelState::Quiet | ChannelState::Merged => {
            palette.muted_foreground
        }
    }
}

pub fn condition(condition: &LaunchCondition) -> String {
    match condition {
        LaunchCondition::AgentMerged { label } => tr!("le merge de {label}", "the merge of {label}"),
        LaunchCondition::MergeRequestMerged { url } => tr!("le merge de {url}", "the merge of {url}"),
        LaunchCondition::Date { at } => format::date_time(at),
    }
}
