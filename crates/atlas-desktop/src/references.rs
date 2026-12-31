// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a channel is about: its tasks, its merge requests, its tickets and the pages they come from.

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    Div, Entity, FontWeight, InteractiveElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use crate::chat_card::describe;
use crate::factory::Factory;
use crate::markdown::is_external_link;
use crate::store::Store;
use crate::tasks;
use crate::theme::{Palette, text};
use crate::ui::KeyboardStop as _;

/// Where a reference leads.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Task(String),
    /// A merge request Atlas shows itself.
    Delivery(String),
    Page(String),
    Nowhere,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    icon: IconName,
    title: String,
    note: String,
    target: Target,
}

/// The references of a channel, in named groups, without the empty ones.
pub fn references(factory: &Factory, channel_id: &str) -> Vec<(String, Vec<Reference>)> {
    let channel = factory.channel(channel_id).map(AsRef::as_ref);
    let tasks: Vec<_> = factory
        .tasks
        .iter()
        .filter(|task| task.channel_id.as_deref() == Some(channel_id))
        .collect();
    let (live, archived) = factory.channel_agents(channel_id);
    let agents: Vec<_> = live.iter().chain(&archived).collect();

    let task_rows = tasks.iter().map(|task| {
        let (icon, note) = tasks::standing(task, channel);
        Reference {
            icon,
            title: task.title.clone(),
            note,
            target: Target::Task(task.id.clone()),
        }
    });

    let mut requests: Vec<Reference> = Vec::new();
    for request in agents.iter().flat_map(|agent| &agent.merge_requests) {
        let is_shown = factory.deliveries.iter().any(|delivery| delivery.url == request.url);
        let target = if is_shown {
            Target::Delivery(request.url.clone())
        } else {
            Target::Page(request.url.clone())
        };
        // Two agents of a channel may work on the same one.
        if requests.iter().all(|known| known.target != target) {
            requests.push(Reference {
                icon: IconName::Merge,
                title: request.title.clone().unwrap_or_else(|| request.url.clone()),
                note: describe(request),
                target,
            });
        }
    }

    let mut tickets: Vec<Reference> = Vec::new();
    for origin in tasks.iter().flat_map(|task| &task.origins) {
        let Some(url) = &origin.url else { continue };
        let target = Target::Page(url.clone());
        if tickets.iter().all(|known| known.target != target) {
            tickets.push(Reference {
                icon: IconName::Link,
                title: origin.label.clone().unwrap_or_else(|| url.clone()),
                note: url.clone(),
                target,
            });
        }
    }
    let named = channel.and_then(|channel| channel.ticket_ref.as_ref());
    let named = named.map(String::as_str).into_iter();
    for ticket_ref in named.chain(agents.iter().filter_map(|agent| agent.ticket())) {
        if !ticket_ref.is_empty() && !tickets.iter().any(|known| known.title.contains(ticket_ref)) {
            tickets.push(Reference {
                icon: IconName::Tag,
                title: ticket_ref.to_owned(),
                note: String::new(),
                target: Target::Nowhere,
            });
        }
    }

    [
        (tr!("Tâches", "Tasks"), task_rows.collect()),
        ("Merge requests".to_owned(), requests),
        (tr!("Tickets et liens", "Tickets and links"), tickets),
    ]
    .into_iter()
    .filter(|(_, rows)| !rows.is_empty())
    .collect()
}

pub fn row(id: String, reference: &Reference, store: &Entity<Store>, palette: &Palette) -> gpui_kit::Stateful<Div> {
    let is_open = match &reference.target {
        Target::Nowhere => false,
        Target::Page(url) => is_external_link(url),
        Target::Task(_) | Target::Delivery(_) => true,
    };
    let (store, target, hover) = (store.clone(), reference.target.clone(), palette.bubble);
    div()
        .id(SharedString::from(id))
        .flex()
        .gap_2()
        .rounded(px(12.0))
        .px_2()
        .py(px(6.0))
        .child(
            div()
                .flex()
                .flex_none()
                .h(px(20.0))
                .items_center()
                .child(Icon::new(reference.icon).color(palette.subtle)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .line_clamp(2)
                        .font_weight(FontWeight::MEDIUM)
                        .child(reference.title.clone()),
                )
                .when(!reference.note.is_empty(), |column| {
                    column.child(
                        div()
                            .truncate()
                            .text_size(text::SMALL)
                            .line_height(px(16.0))
                            .text_color(palette.muted_foreground)
                            .child(reference.note.clone()),
                    )
                }),
        )
        .when(is_open, |row| {
            row.cursor_pointer()
                .keyboard_stop(palette)
                .hover(move |style| style.bg(hover))
                .on_click(move |_, _, cx| match target.clone() {
                    Target::Task(id) => store.update(cx, |store, cx| store.open_task(id, cx)),
                    Target::Delivery(url) => store.update(cx, |store, cx| store.open_delivery(Some(url), cx)),
                    Target::Page(url) => cx.open_url(&url),
                    Target::Nowhere => {}
                })
        })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::factory::tests::{agent, empty};

    #[test]
    fn a_channel_lists_each_of_its_references_once() {
        let _english = atlas_i18n::scoped(atlas_i18n::Language::En);
        let mut factory = empty();
        let request = json!([{ "url": "https://example.com/mr/1", "forge": null, "project": "shop", "number": 1,
            "title": "Add the VAT number", "state": "open", "pipeline": null, "pendingThreads": 0,
            "answeredThreads": 0, "checkedAt": null, "readError": null }]);
        let of_channel = |id: &str, channel: &str| {
            let changes = json!({ "channel": { "id": channel, "title": channel }, "ticketRef": "APP-1",
                "mergeRequests": request });
            std::sync::Arc::new(agent(id, changes))
        };
        factory.agents = vec![of_channel("a", "c1"), of_channel("b", "c1"), of_channel("c", "c2")];
        let task = json!({ "id": "t", "title": "Check the number", "summary": "", "sections": [], "state": "running",
            "kind": "fix", "rank": 0, "isSorted": true, "isOutdated": false, "project": null, "channelId": "c1",
            "origins": [{ "author": "master", "label": "APP-1", "url": "https://example.com/APP-1" }],
            "reason": null, "conditions": [], "priority": "normal", "priorityReason": null, "comments": [],
            "isAnswering": false, "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z" });
        factory.tasks = vec![std::sync::Arc::new(serde_json::from_value(task).expect("a task"))];

        let found = references(&factory, "c1");
        let titles: Vec<_> = found
            .iter()
            .map(|(name, rows)| {
                let titles: Vec<_> = rows.iter().map(|row| row.title.as_str()).collect();
                (name.as_str(), titles)
            })
            .collect();
        assert_eq!(
            titles,
            [
                ("Tasks", vec!["Check the number"]),
                ("Merge requests", vec!["Add the VAT number"]),
                ("Tickets and links", vec!["APP-1"]),
            ]
        );
        assert!(references(&factory, "nothing").is_empty());
    }
}
