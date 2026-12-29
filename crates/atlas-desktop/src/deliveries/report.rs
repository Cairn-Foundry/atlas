// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The reading view of one delivery: its header and actions, its report, and the empty sheet.

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Hsla, IntoElement, ParentElement, Styled, Window, div, px};

use super::evidence::captures;
use super::labels::{by_author, is_approved, kind_label, risk_color, risk_label, subject};
use super::{DeliveriesView, call_key, heading};
use crate::markdown::{is_external_link, markdown};
use crate::model::{DeliveryApproval, DeliveryView, ReviewProgress};
use crate::theme::{Palette, text};
use crate::ui::{Pill, call_pill, disc, drag_area, menu, menu_row, pill, round_button};

const COLUMN_WIDTH: f32 = 760.0;

impl DeliveriesView {
    fn menu(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        if is_external_link(&delivery.url) {
            let url = delivery.url.clone();
            rows.push(menu_row(
                "open-forge",
                IconName::External,
                tr!("Ouvrir sur la forge", "Open on the forge"),
                palette.foreground,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.is_menu_open = false;
                    cx.open_url(&url);
                    cx.notify();
                }),
            ));
        }
        if let Some(id) = delivery.channel_id.clone() {
            rows.push(menu_row(
                "open-channel",
                IconName::Chat,
                tr!("Ouvrir le channel", "Open the channel"),
                palette.foreground,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.is_menu_open = false;
                    this.store.update(cx, |store, cx| store.open_channel(&id, cx));
                }),
            ));
        }
        let close = |this: &mut Self, _: &mut Context<Self>| this.is_menu_open = false;
        menu(&self.focus, palette, cx, close, rows)
    }

    pub(super) fn header(
        &self,
        delivery: &DeliveryView,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = self.store.read(cx);
        let key = call_key(delivery);
        let (icon, kind) = kind_label(delivery.kind);
        let change = match &delivery.assigned {
            None => Some(call_pill(
                &key,
                tr!("Demander un changement", "Ask for a change"),
                Pill::Quiet,
                store,
                palette,
                cx.listener(|this, _, window, cx| this.start_change(window, cx)),
            )),
            Some(assigned) if assigned.review == ReviewProgress::UnderWay => None,
            Some(_) => {
                let picked = delivery.clone();
                Some(call_pill(
                    &key,
                    tr!("Relire à nouveau", "Review again"),
                    Pill::Quiet,
                    store,
                    palette,
                    cx.listener(move |this, _, _, cx| this.review_again(&picked, cx)),
                ))
            }
        };
        let approved = is_approved(delivery);
        let picked = delivery.clone();
        let approve = call_pill(
            &key,
            if approved {
                tr!("Retirer l'approbation", "Take the approval back")
            } else {
                tr!("Approuver", "Approve")
            },
            Pill::Quiet,
            store,
            palette,
            cx.listener(move |this, _, _, cx| this.approve(&picked, !approved, cx)),
        );
        let picked = delivery.clone();
        // What still waits for something may be merged, but not by a habit of the hand.
        let (label, look) = if delivery.blocker.is_some() {
            (tr!("Merger quand même", "Merge anyway"), Pill::Danger)
        } else {
            (tr!("Merger", "Merge"), Pill::Accent)
        };
        let merge = call_pill(
            &key,
            label,
            look,
            store,
            palette,
            cx.listener(move |this, _, _, cx| {
                let key = call_key(&picked);
                this.merge(std::slice::from_ref(&picked), key, cx);
            }),
        );
        let more = round_button(
            "delivery-menu",
            IconName::More,
            tr!("Autres actions", "More actions"),
            36.0,
            palette,
            cx.listener(|this, _, window, cx| {
                this.is_menu_open = !this.is_menu_open;
                if this.is_menu_open {
                    this.focus.focus(window, cx);
                }
                cx.notify();
            }),
        );
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .py(px(14.0))
            .pl_6()
            .pr_5()
            .border_b_1()
            .border_color(palette.line)
            .child(disc(icon, 36.0, palette.bubble, palette.foreground))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .pl_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(text::HEADING)
                            .line_height(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title(delivery, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_size(text::LABEL)
                            .line_height(px(17.0))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(risk_color(delivery.risk, palette))
                                    .child(risk_label(delivery.risk)),
                            )
                            .child(div().min_w_0().truncate().text_color(palette.subtle).child(kind)),
                    ),
            )
            .children(change)
            .child(approve)
            .child(merge)
            .child(
                div()
                    .relative()
                    .child(more)
                    .children(self.is_menu_open.then(|| self.menu(delivery, palette, cx))),
            );
        drag_area(bar, "delivery-header", window, cx).into_any_element()
    }

    /// Why it is where it is, and what it waits for.
    fn notes(delivery: &DeliveryView, palette: &Palette) -> Div {
        let chip = |icon: IconName, text: String, fill: Hsla, color: Hsla| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(26.0))
                .px_3()
                .rounded(px(13.0))
                .bg(fill)
                .text_size(text::LABEL)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(Icon::new(icon).color(color))
                .child(text)
        };
        let waiting = |icon, text| chip(icon, text, palette.waiting_wash, palette.waiting_text);
        let approval = delivery.approval.map(|approval| match approval {
            DeliveryApproval::Master => chip(
                IconName::Check,
                tr!("Approuvée par vous, dans Atlas", "Approved by you, in Atlas"),
                palette.accent_wash,
                palette.accent_text,
            ),
            DeliveryApproval::Atlas => chip(
                IconName::Agent,
                tr!("Approuvée par Atlas", "Approved by Atlas"),
                palette.accent_wash,
                palette.accent_text,
            ),
            DeliveryApproval::Suggested => chip(
                IconName::Agent,
                tr!("Atlas l'aurait approuvée", "Atlas would have approved it"),
                palette.bubble,
                palette.subtle,
            ),
        });
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(chip(
                IconName::Folder,
                delivery.project.clone(),
                palette.bubble,
                palette.subtle,
            ))
            .children(delivery.assigned.as_ref().map(|assigned| {
                chip(
                    IconName::Eye,
                    tr!("Attribuée à vous, {}", "Assigned to you, {}", by_author(assigned)),
                    palette.bubble,
                    palette.subtle,
                )
            }))
            .children(delivery.blocker.clone().map(|text| waiting(IconName::Clock, text)))
            .children(
                delivery
                    .reasons
                    .iter()
                    .map(|reason| waiting(IconName::Warning, reason.clone())),
            )
            .children(approval)
    }

    fn change_card(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let field = self.change.as_ref()?;
        let picked = delivery.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .rounded(px(22.0))
                .bg(palette.bubble)
                .p_4()
                .child(heading(tr!("Ce qui doit changer", "What must change")))
                .child(field.clone())
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(pill(
                            "send-change",
                            tr!("Envoyer à l'agent", "Send to the agent"),
                            Pill::Accent,
                            false,
                            palette,
                            cx.listener(move |this, _, _, cx| this.send_change(&picked, cx)),
                        ))
                        .child(pill(
                            "cancel-change",
                            tr!("Annuler", "Cancel"),
                            Pill::Outline,
                            false,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.change = None;
                                cx.notify();
                            }),
                        )),
                ),
        )
    }

    pub(super) fn sheet(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let read = store
            .delivery
            .as_ref()
            .filter(|read| read.url == delivery.url)
            .and_then(|read| read.detail.as_ref());
        let said = |text: String, color| div().text_size(text::BODY).text_color(color).child(text);
        let block = |index: usize, title: &str, text: &str| {
            let id = format!("delivery-section:{}:{index}", delivery.url);
            div().flex().flex_col().gap_1().child(heading(title.to_owned())).child(
                markdown(id, text, &store.factory.agents, &[], &self.store)
                    .text_size(text::BODY)
                    .line_height(px(22.0))
                    .text_color(palette.subtle),
            )
        };
        let detail = read.and_then(|read| read.as_ref().ok());
        let captures = detail.and_then(|detail| captures(&detail.captures, palette));
        let environment = detail.and_then(|detail| self.environment(delivery, detail, palette, cx));
        let (sections, changes) = match read {
            Some(Ok(detail)) => (
                detail
                    .sections
                    .iter()
                    .enumerate()
                    .map(|(index, section)| block(index, &section.title, &section.text))
                    .collect(),
                self.changes(detail, palette, cx),
            ),
            Some(Err(reason)) => (Vec::new(), said(reason.clone(), palette.blocked_text)),
            None => (
                Vec::new(),
                said(
                    tr!("Lecture des changements...", "Reading the changes..."),
                    palette.subtle,
                ),
            ),
        };
        let failure = store.failure(
            &call_key(delivery),
            tr!("L'action n'a pas abouti.", "The action did not go through."),
        );
        div()
            .mx_auto()
            .w_full()
            .max_w(px(COLUMN_WIDTH))
            .flex()
            .flex_col()
            .gap_6()
            .children(failure.map(|text| said(text, palette.blocked_text)))
            .child(
                div()
                    .text_size(text::TITLE)
                    .line_height(px(36.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(subject(&delivery.title)),
            )
            .child(Self::notes(delivery, palette))
            .children(self.change_card(delivery, palette, cx))
            .children(captures)
            .children(sections)
            .children(environment)
            .child(changes)
    }

    pub(super) fn nothing(palette: &Palette) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(disc(IconName::Merge, 56.0, palette.bubble, palette.subtle))
            .child(
                div().text_size(text::HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Rien à relire", "Nothing to read")),
            )
            .child(
                div()
                    .max_w(px(420.0))
                    .text_center().text_size(text::BODY)
                    .line_height(px(22.0))
                    .text_color(palette.subtle)
                    .child(tr!(
                        "Les MR des agents et celles qui vous sont attribuées arrivent ici, relues, avec leur niveau de risque.",
                        "The MRs of the agents and those assigned to you come here, reviewed, with their level of risk."
                    )),
            )
    }
}
