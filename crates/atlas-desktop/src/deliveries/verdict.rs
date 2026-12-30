// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the master answers to a merge request: a change asked of its agent, or, when it is someone
//! else's, an approval, a request for changes or a comment on the forge.

use adret::components::choice::Switch;
use adret::components::text_input::TextInput;
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Div, Entity, Focusable, IntoElement, ParentElement, Styled, Window, div,
    point, prelude::FluentBuilder, px,
};

use super::labels::is_approved;
use super::{DeliveriesView, call_key, delivery_ref, heading};
use crate::model::{DeliveryView, ReviewProgress, Verdict};
use crate::theme::{Palette, text};
use crate::ui::{Pill, bare_pill, call_pill, menu, menu_row, pill};

/// What the master is writing about the merge request on the sheet.
pub(super) struct Writing {
    field: Entity<TextInput>,
    /// None for a change asked of its agent.
    verdict: Option<Verdict>,
    /// Whether the findings of the agent go with it.
    has_findings: bool,
}

/// How many findings of the last review its author has not been told.
fn unpublished(delivery: &DeliveryView, view: &DeliveriesView, cx: &App) -> usize {
    let is_ready = delivery
        .assigned
        .as_ref()
        .is_some_and(|assigned| !assigned.is_published && assigned.review == ReviewProgress::UpToDate);
    let detail = view.detail(cx).filter(|_| is_ready);
    detail.map_or(0, |detail| detail.findings.iter().flatten().count())
}

impl DeliveriesView {
    pub(super) fn start_change(&mut self, verdict: Option<Verdict>, window: &mut Window, cx: &mut Context<Self>) {
        let (label, example) = match verdict {
            None => (
                tr!("Ce qui doit changer", "What must change"),
                tr!(
                    "Par exemple : le bouton doit rester visible quand la liste est vide",
                    "For example: the button must stay visible when the list is empty"
                ),
            ),
            Some(_) => (
                tr!("Votre message", "Your message"),
                tr!("Votre message pour l'auteur", "Your message for the author"),
            ),
        };
        let field = cx.new(|cx| TextInput::area(label, 3, cx).placeholder(example));
        field.focus_handle(cx).focus(window, cx);
        self.is_verdict_menu_open = false;
        self.change = Some(Writing {
            field,
            verdict,
            has_findings: verdict == Some(Verdict::RequestChanges),
        });
        // It is written at the top of the sheet.
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        cx.notify();
    }

    fn send_change(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let Some(writing) = &self.change else { return };
        let words = writing.field.read(cx).text().trim().to_owned();
        let has_findings = writing.has_findings && unpublished(delivery, self, cx) > 0;
        if words.is_empty() && !has_findings {
            return;
        }
        match writing.verdict {
            Some(verdict) => self.give_verdict(delivery, verdict, &words, has_findings, cx),
            None => {
                let mut body = delivery_ref(delivery);
                body["text"] = words.into();
                self.store.update(cx, |store, cx| {
                    store.act(call_key(delivery), cx, move |client| {
                        client.post(routes::DELIVERY_CHANGE, Some(&body))
                    });
                });
            }
        }
        self.change = None;
        cx.notify();
    }

    fn give_verdict(
        &self,
        delivery: &DeliveryView,
        verdict: Verdict,
        words: &str,
        has_findings: bool,
        cx: &mut Context<Self>,
    ) {
        let mut body = delivery_ref(delivery);
        body["verdict"] = serde_json::json!(verdict);
        body["text"] = words.into();
        body["hasFindings"] = has_findings.into();
        self.store.update(cx, |store, cx| {
            store.act(call_key(delivery), cx, move |client| {
                client.post(routes::DELIVERY_VERDICT, Some(&body))
            });
        });
    }

    /// Sends the findings of the agent to the author, each on its line.
    pub(super) fn publish_button(
        &self,
        delivery: &DeliveryView,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let assigned = delivery.assigned.as_ref()?;
        if assigned.is_published {
            let note = div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .text_size(text::LABEL)
                .text_color(palette.muted_foreground)
                .child(Icon::new(IconName::Check).size(px(14.0)))
                .child(tr!("Retours publiés", "Findings published"));
            return Some(note.into_any_element());
        }
        if unpublished(delivery, self, cx) == 0 {
            return None;
        }
        let picked = delivery.clone();
        let publish = call_pill(
            &call_key(delivery),
            tr!("Publier les retours", "Publish the findings"),
            Pill::Quiet,
            self.store.read(cx),
            palette,
            cx.listener(move |this, _, _, cx| this.give_verdict(&picked, Verdict::Comment, "", true, cx)),
        );
        Some(publish.into_any_element())
    }

    /// The approval, and for the work of someone else what can be said instead of it.
    pub(super) fn approve_button(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let is_approved = is_approved(delivery);
        let picked = delivery.clone();
        let approve = call_pill(
            &call_key(delivery),
            if is_approved {
                tr!("Retirer l'approbation", "Take the approval back")
            } else {
                tr!("Approuver", "Approve")
            },
            Pill::Quiet,
            store,
            palette,
            cx.listener(move |this, _, _, cx| this.approve(&picked, !is_approved, cx)),
        );
        if delivery.assigned.is_none() {
            return approve.into_any_element();
        }
        let more = bare_pill(
            "verdict-menu",
            tr!("Répondre autrement", "Answer another way"),
            Pill::Quiet,
            store.is_pending(&call_key(delivery)),
            palette,
            cx.listener(|this, _, window, cx| {
                this.is_verdict_menu_open = !this.is_verdict_menu_open;
                if this.is_verdict_menu_open {
                    this.focus.focus(window, cx);
                }
                cx.notify();
            }),
        )
        .px_3()
        .rounded_l(px(6.0))
        .child(Icon::new(IconName::CaretDown));
        let popover = self.is_verdict_menu_open.then(|| {
            let row = |id: &'static str, icon, label: String, verdict| {
                menu_row(
                    id,
                    icon,
                    label,
                    palette.foreground,
                    palette,
                    cx.listener(move |this, _, window, cx| this.start_change(Some(verdict), window, cx)),
                )
            };
            let rows = [
                row(
                    "request-changes",
                    IconName::Edit,
                    tr!("Demander des changements", "Request changes"),
                    Verdict::RequestChanges,
                ),
                row("comment", IconName::Chat, tr!("Commenter", "Comment"), Verdict::Comment),
            ];
            let close = |this: &mut Self, _: &mut Context<Self>| this.is_verdict_menu_open = false;
            menu(&self.focus, palette, cx, close, rows)
        });
        div()
            .flex()
            .flex_none()
            .gap(px(2.0))
            .child(approve.rounded_r(px(6.0)))
            .child(div().relative().flex_none().child(more).children(popover))
            .into_any_element()
    }

    pub(super) fn change_card(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let writing = self.change.as_ref()?;
        let (title, send) = match writing.verdict {
            None => (
                tr!("Ce qui doit changer", "What must change"),
                tr!("Envoyer à l'agent", "Send to the agent"),
            ),
            Some(Verdict::RequestChanges) => (
                tr!("Demander des changements", "Request changes"),
                tr!("Demander les changements", "Request the changes"),
            ),
            Some(Verdict::Comment) => (tr!("Commenter", "Comment"), tr!("Publier", "Publish")),
        };
        let count = unpublished(delivery, self, cx);
        let findings = (writing.verdict.is_some() && count > 0).then(|| {
            let label = match count {
                1 => tr!("Joindre le retour de l'agent", "Join the finding of the agent"),
                _ => tr!(
                    "Joindre les {count} retours de l'agent",
                    "Join the {count} findings of the agent"
                ),
            };
            let view = cx.entity();
            let joined = Switch::new("join-findings", label.clone(), writing.has_findings)
                .without_label()
                .on_change(move |is_on, _, cx| {
                    view.update(cx, |this, cx| {
                        if let Some(writing) = &mut this.change {
                            writing.has_findings = is_on;
                        }
                        cx.notify();
                    });
                });
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(text::LABEL)
                .child(joined)
                .child(label)
        });
        let picked = delivery.clone();
        let actions = div()
            .flex()
            .gap_2()
            .child(pill(
                "send-change",
                send,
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
            ));
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .rounded(px(22.0))
                .bg(palette.bubble)
                .p_4()
                .child(heading(title))
                .child(writing.field.clone())
                .when_some(findings, |card, findings| card.child(findings))
                .child(actions),
        )
    }
}
