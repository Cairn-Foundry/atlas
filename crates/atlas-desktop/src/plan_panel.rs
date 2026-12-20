// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The plan an agent submitted, and the decision on it: approve it, or send it back with what to change.

use atlas_i18n::tr;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, Styled, Window, div, px,
};
use serde_json::{Value, json};

use crate::client::path_segment;

use crate::format;
use crate::markdown::markdown;
use crate::model::PendingPlanView;
use crate::recap::field_title;
use crate::store::Store;
use crate::theme::Palette;
use crate::ui::{ButtonLook, button};

const COMMENT_MIN_ROWS: usize = 4;
const COMMENT_MAX_ROWS: usize = 13;

enum Decision {
    Idle,
    /// Sent, and not refused so far: the agent has yet to come back without the plan.
    Sent,
    Failed(String),
}

pub struct PlanPanel {
    store: Entity<Store>,
    agent_id: String,
    plan: PendingPlanView,
    comment: Entity<TextareaState>,
    decision: Decision,
}

impl PlanPanel {
    pub fn new(
        store: Entity<Store>,
        agent_id: String,
        plan: PendingPlanView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let comment = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(COMMENT_MIN_ROWS, COMMENT_MAX_ROWS)
                .placeholder(tr!(
                    "Décrivez les changements à apporter au plan. Laissez vide pour l'approuver tel quel.",
                    "Describe the changes to make to the plan. Leave it empty to approve it as it is."
                ))
        });
        cx.subscribe(&comment, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            agent_id,
            plan,
            comment,
            decision: Decision::Idle,
        }
    }

    fn comment(&self, cx: &Context<Self>) -> String {
        self.comment.read(cx).value().trim().to_owned()
    }

    fn decide(&mut self, decision: &Value, cx: &mut Context<Self>) {
        self.decision = Decision::Sent;
        cx.notify();
        let path = format!("/api/agents/{}/plan-decision", path_segment(&self.agent_id));
        let body = json!({ "stepId": self.plan.step_id, "version": self.plan.version, "decision": decision });
        let answer = self
            .store
            .read(cx)
            .request(cx, move |client| client.post(&path, Some(&body)));
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let unreachable = tr!("Atlas est injoignable, réessayez.", "Atlas is unreachable, try again.");
                let _ = this.update(cx, |this, cx| {
                    this.decision = Decision::Failed(error.message_or(unreachable));
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl Render for PlanPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let store = self.store.read(cx);
        let plan = &self.plan;
        let fields: Vec<_> = plan
            .fields
            .iter()
            .map(|field| {
                let id = format!("plan:{}:{}:{}", plan.step_id, plan.version, field.name);
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.muted_foreground)
                            .child(field_title(&field.name)),
                    )
                    .child(markdown(id, &field.text, &store.factory.agents, &[], &self.store))
            })
            .collect();
        let is_busy = matches!(self.decision, Decision::Sent);
        let comment = self.comment(cx);
        let (status, status_color) = match &self.decision {
            Decision::Failed(reason) => (reason.clone(), palette.blocked_text),
            Decision::Idle | Decision::Sent => {
                let time = format::message_time(&plan.submitted_at, store.now);
                let version = plan.version;
                (format!("Version {version}, {time}"), palette.muted_foreground)
            }
        };
        let is_focused = self.comment.focus_handle(cx).is_focused(window);
        let ask = button(
            "request-changes",
            tr!("Demander des changements", "Request changes"),
            ButtonLook::Outline,
            is_busy || comment.is_empty(),
            &palette,
            cx.listener(move |this, _, _, cx| {
                let decision = json!({ "type": "request-changes", "comment": this.comment(cx) });
                this.decide(&decision, cx);
            }),
        );
        let approve = button(
            "approve-plan",
            tr!("Approuver", "Approve"),
            ButtonLook::Primary,
            is_busy,
            &palette,
            cx.listener(|this, _, _, cx| this.decide(&json!({ "type": "approve" }), cx)),
        );
        let tall = |look: gpui_kit::Stateful<gpui_kit::Div>| {
            look.h(px(44.0)).rounded(px(10.0)).px(px(14.0)).text_size(px(13.0))
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div().id("plan-text").flex_1().min_h_0().overflow_y_scroll().child(
                    div()
                        .mx_auto()
                        .w_full()
                        .max_w(px(720.0))
                        .flex()
                        .flex_col()
                        .gap_5()
                        .px_8()
                        .pt_6()
                        .pb_8()
                        .children(fields),
                ),
            )
            .child(
                div().flex_none().px_8().pb_5().child(
                    div()
                        .mx_auto()
                        .w_full()
                        .max_w(px(720.0))
                        .rounded(px(14.0))
                        .border_1()
                        .border_color(if is_focused {
                            palette.ring.opacity(0.6)
                        } else {
                            palette.border
                        })
                        .bg(palette.card)
                        .child(
                            div().px_2().pt_2().text_size(px(14.0)).child(
                                Textarea::new(&self.comment)
                                    .appearance(false)
                                    .disabled(is_busy)
                                    .aria_label(tr!("Changements à apporter", "Changes to make")),
                            ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_4()
                                .pt_2()
                                .pb_3()
                                .child(div().text_size(px(12.0)).text_color(status_color).child(status))
                                .child(div().ml_auto().flex().gap_2().child(tall(ask)).child(tall(approve))),
                        ),
                ),
            )
    }
}
