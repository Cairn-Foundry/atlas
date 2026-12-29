// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The bricks tab of the settings: which bricks are in service, and how long their cache lives.

use std::rc::Rc;

use adret::components::choice::Switch;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AppContext as _, Context, Div, FontWeight, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use super::brick_form::{BrickForm, Closed};
use super::rows::{hint, measure_description, muted_line};
use super::{DESCRIPTION_LINES, SettingsView};
use crate::model::BrickSummary;
use crate::navigation::search_field;
use crate::theme::{MONO_FONT, Palette, text};
use crate::ui::{KeyboardStop as _, Pill, nothing_found, pill, segments, tag};

const CACHE_TTLS: [&str; 2] = ["5m", "1h"];

impl SettingsView {
    /// One change at a time: the snapshot the daemon sends after it moves the control.
    fn change_brick(&mut self, brick_id: &str, route: &str, body: Value, cx: &mut Context<Self>) {
        if self.pending_brick.is_some() {
            return;
        }
        self.brick_failure = None;
        self.pending_brick = Some(brick_id.to_owned());
        cx.notify();
        let path = routes::path(route, &[brick_id]);
        let answer = self
            .store
            .read(cx)
            .request(cx, move |client| client.post(&path, Some(&body)));
        let brick_id = brick_id.to_owned();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.pending_brick = None;
                if let Err(error) = answer {
                    let reason = error.message_or(tr!(
                        "Le changement n'a pas abouti. Le daemon répond-il ?",
                        "The change did not go through. Is the daemon answering?"
                    ));
                    this.brick_failure = Some((brick_id, reason));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn description(&self, brick: &BrickSummary, palette: &Palette, cx: &Context<Self>) -> Div {
        let is_expanded = self.expanded_brick.as_ref() == Some(&brick.id);
        let has_more = is_expanded || self.clamped_bricks.borrow().contains(&brick.id);
        let (brick_id, strong) = (brick.id.clone(), palette.foreground);
        let clamped = Rc::clone(&self.clamped_bricks);
        div()
            .flex()
            .flex_col()
            .items_start()
            .child(
                muted_line(brick.description.clone(), palette)
                    .relative()
                    .w_full()
                    .when(!is_expanded, |text| text.line_clamp(DESCRIPTION_LINES))
                    .child(measure_description(
                        brick.id.clone(),
                        brick.description.clone(),
                        clamped,
                        cx.entity_id(),
                    )),
            )
            .when(has_more, |column| {
                column.child(
                    div()
                        .id(SharedString::from(format!("more:{}", brick.id)))
                        .text_size(text::SMALL)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.subtle)
                        .cursor_pointer()
                        .keyboard_stop(palette)
                        .hover(move |style| style.text_color(strong).underline())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.expanded_brick = (!is_expanded).then(|| brick_id.clone());
                            cx.notify();
                        }))
                        .child(if is_expanded {
                            tr!("Voir moins", "Show less")
                        } else {
                            tr!("Voir plus", "Show more")
                        }),
                )
            })
    }

    fn brick_row(&self, brick: &BrickSummary, is_first: bool, palette: &Palette, cx: &Context<Self>) -> Div {
        let failure = self.brick_failure.as_ref().filter(|(id, _)| *id == brick.id);
        let effort = brick
            .effort
            .as_ref()
            .map(|effort| tag(format!("Effort {effort}"), palette));
        let watch = brick
            .is_watch
            .then(|| tag(tr!("Exécutée par Atlas", "Run by Atlas"), palette));
        let cache = brick.cache_ttl.as_ref().map(|ttl| {
            let brick_id = brick.id.clone();
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(text::TINY)
                        .text_color(palette.muted_foreground)
                        .child("Cache"),
                )
                .child(segments(
                    SharedString::from(format!("cache:{}", brick.id)),
                    tr!("Durée du cache", "Cache lifetime"),
                    ["5 min".to_owned(), "1 h".to_owned()],
                    CACHE_TTLS.iter().position(|option| option == ttl),
                    cx.listener(move |this, picked: &usize, _, cx| {
                        let body = json!({ "cacheTtl": CACHE_TTLS[*picked] });
                        this.change_brick(&brick_id, routes::BRICK_CACHE_TTL, body, cx);
                    }),
                ))
        });
        let (brick_id, settings) = (brick.id.clone(), cx.entity());
        div()
            .flex()
            .items_start()
            .gap_4()
            .py_3()
            .when(!is_first, |row| row.border_t_1().border_color(palette.line))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .when(brick.is_disabled, |text| text.opacity(0.6))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap_x_2()
                            .text_size(text::LABEL)
                            .font_weight(FontWeight::MEDIUM)
                            .child(brick.name.clone())
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(text::TINY)
                                    .text_color(palette.muted_foreground)
                                    .child(brick.id.clone()),
                            )
                            .children(effort)
                            .children(watch),
                    )
                    .child(self.description(brick, palette, cx))
                    .children(failure.map(|(_, reason)| {
                        muted_line(reason.clone(), palette)
                            .mt_1()
                            .text_color(palette.blocked_text)
                    })),
            )
            .children(cache)
            .child(
                Switch::new(
                    SharedString::from(format!("brick:{}", brick.id)),
                    brick.name.clone(),
                    !brick.is_disabled,
                )
                .without_label()
                .on_change(move |is_enabled, _, cx| {
                    settings.update(cx, |this, cx| {
                        this.change_brick(&brick_id, routes::BRICK_ENABLED, json!({ "isEnabled": is_enabled }), cx);
                    });
                }),
            )
    }

    pub(super) fn bricks(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let query = self.brick_search.read(cx).text().trim().to_lowercase();
        let mut bricks: Vec<_> = self.store.read(cx).factory.bricks.iter().collect();
        bricks.retain(|brick| {
            [&brick.name, &brick.id, &brick.description]
                .iter()
                .any(|text| text.to_lowercase().contains(&query))
        });
        bricks.sort_by_cached_key(|brick| brick.name.to_lowercase());
        let nothing = (bricks.is_empty() && !query.is_empty())
            .then(|| nothing_found(self.brick_search.read(cx).text().trim(), palette));
        let rows = bricks
            .into_iter()
            .enumerate()
            .map(|(index, brick)| self.brick_row(brick, index == 0, palette, cx));
        let create = pill(
            "new-brick",
            tr!("Nouvelle brique", "New brick"),
            Pill::Accent,
            self.brick_form.is_some(),
            palette,
            cx.listener(|this, _, _, cx| this.describe_brick(cx)),
        );
        div()
            .child(hint(
                tr!(
                    "Une brique désactivée n'entre plus dans aucun nouveau parcours ; les agents qui l'ont déjà la gardent. Le cache est la durée de vie du cache de prompt des prochaines sessions de la brique.",
                    "A disabled brick joins no new workflow; the agents that already have it keep it. The cache is how long the prompt cache of the next sessions of the brick lives."
                ),
                palette,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_6()
                    .pt_4()
                    .child(
                        search_field(&self.brick_search, palette)
                            .flex_1()
                            .min_w_0()
                            .bg(palette.bubble),
                    )
                    .child(create),
            )
            .children(self.brick_form.clone().map(|form| div().px_6().pt_4().child(form)))
            .child(div().px_6().pb_4().children(rows).children(nothing))
    }

    fn describe_brick(&mut self, cx: &mut Context<Self>) {
        let form = cx.new(|cx| BrickForm::new(self.store.clone(), cx));
        cx.subscribe(&form, |this, _, _: &Closed, cx| {
            this.brick_form = None;
            cx.notify();
        })
        .detach();
        self.brick_form = Some(form);
        cx.notify();
    }
}
