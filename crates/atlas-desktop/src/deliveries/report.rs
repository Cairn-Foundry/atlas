// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The reading view of one delivery: its header and actions, its report, and the empty sheet.

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, FontWeight, Hsla, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, relative,
};

use super::evidence::captures;
use super::labels::{
    approvers_label, by_author, is_approved, is_mergeable, kind_label, risk_color, risk_label, verdict_label,
};
use super::pipeline::pipeline_card;
use super::review::risk_card;
use super::{DeliveriesView, call_key, heading};
use crate::markdown::is_external_link;
use crate::model::{AwaitingState, DeliveryApproval, DeliveryView, ReviewProgress};
use crate::theme::{Palette, text};
use crate::ui::{
    Pill, bare_pill, call_pill, context_menu, disc, dot, drag_area, menu, menu_row, round_button, skeleton, tip,
};

const COLUMN_WIDTH: f32 = 760.0;
/// Code is wider than prose, and its tree is beside it.
const CHANGES_WIDTH: f32 = 1240.0;

/// What a row of the menu of a merge request does with it.
type DeliveryAction = Box<dyn Fn(&mut DeliveriesView, &DeliveryView, &mut Window, &mut Context<DeliveriesView>)>;

/// Whether an agent can go over the work of someone else once more: not while it already does.
fn can_be_reviewed_again(delivery: &DeliveryView) -> bool {
    let assigned = delivery.assigned.as_ref();
    assigned.is_some_and(|assigned| assigned.review != ReviewProgress::UnderWay)
}

impl DeliveriesView {
    /// Where a merge request leads to, in the menu of its sheet and in the one of its row.
    fn link_rows(delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Vec<Stateful<Div>> {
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
                    this.close_menus(cx);
                    cx.open_url(&url);
                }),
            ));
            let url = delivery.url.clone();
            rows.push(menu_row(
                "copy-link",
                IconName::Copy,
                tr!("Copier le lien", "Copy the link"),
                palette.foreground,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.close_menus(cx);
                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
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
                    this.close_menus(cx);
                    this.store.update(cx, |store, cx| store.open_channel(&id, cx));
                }),
            ));
        }
        rows
    }

    /// Leaves the merge request to a colleague, or takes it back. The work of someone else already
    /// waits for the user.
    fn awaiting_rows(delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Vec<Stateful<Div>> {
        if delivery.assigned.is_some() {
            return Vec::new();
        }
        let row = |id: &'static str, icon, label: String, is_awaiting: bool| {
            let picked = delivery.clone();
            menu_row(
                id,
                icon,
                label,
                palette.foreground,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.close_menus(cx);
                    this.await_colleague(&picked, is_awaiting, cx);
                }),
            )
        };
        let wait = |label| row("await-colleague", IconName::Clock, label, true);
        match delivery.awaiting {
            None => vec![wait(tr!("Attendre un retour", "Wait for an answer"))],
            Some(AwaitingState::Waiting) => {
                let label = tr!("Ne plus attendre de retour", "Stop waiting for an answer");
                vec![row("stop-awaiting", IconName::Close, label, false)]
            }
            Some(AwaitingState::Answered) => {
                let label = tr!("Marquer le retour comme vu", "Mark the answer as seen");
                vec![
                    row("stop-awaiting", IconName::Check, label, false),
                    wait(tr!("Attendre un nouveau retour", "Wait for another answer")),
                ]
            }
        }
    }

    fn close_menus(&mut self, cx: &mut Context<Self>) {
        self.is_menu_open = false;
        self.row_menu = None;
        cx.notify();
    }

    fn menu(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let is_free = !self.store.read(cx).is_pending(&call_key(delivery));
        let awaiting = is_free.then(|| Self::awaiting_rows(delivery, palette, cx));
        let awaiting = awaiting.into_iter().flatten();
        let rows = awaiting.chain(Self::link_rows(delivery, palette, cx));
        menu(&self.focus, palette, cx, Self::close_menus, rows)
    }

    /// What can be done with the merge request that was right clicked, without opening it first. A
    /// merge that something holds back is only offered on the sheet, where the reason is read.
    pub(super) fn row_menu(&self, palette: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let (url, at) = self.row_menu.as_ref()?;
        let store = self.store.read(cx);
        let delivery = store.factory.deliveries.iter().find(|delivery| delivery.url == *url)?;
        let is_free = !store.is_pending(&call_key(delivery));
        let mut rows = Vec::new();
        let mut row = |id: &'static str, icon, label: String, act: DeliveryAction| {
            let delivery = delivery.clone();
            rows.push(menu_row(
                id,
                icon,
                label,
                palette.foreground,
                palette,
                cx.listener(move |this, _, window, cx| {
                    this.close_menus(cx);
                    act(this, &delivery, window, cx);
                }),
            ));
        };
        row(
            "delivery-open",
            IconName::Eye,
            tr!("Ouvrir", "Open"),
            Box::new(|this, delivery, _, cx| this.show(delivery.url.clone(), cx)),
        );
        if is_free {
            let is_approved = is_approved(delivery);
            let (icon, label) = if is_approved {
                (IconName::Close, tr!("Retirer l'approbation", "Take the approval back"))
            } else {
                (IconName::Check, tr!("Approuver", "Approve"))
            };
            row(
                "delivery-approve",
                icon,
                label,
                Box::new(move |this, delivery, _, cx| this.approve(delivery, !is_approved, cx)),
            );
            if is_mergeable(delivery) && !delivery.has_conflicts {
                row(
                    "delivery-merge",
                    IconName::Merge,
                    tr!("Merger", "Merge"),
                    Box::new(|this, delivery, _, cx| {
                        this.merge(std::slice::from_ref(delivery), call_key(delivery), cx);
                    }),
                );
            }
            row(
                "delivery-discuss",
                IconName::Chat,
                tr!("En discuter", "Discuss it"),
                Box::new(|this, delivery, _, cx| {
                    this.show(delivery.url.clone(), cx);
                    this.store
                        .update(cx, |store, cx| store.open_discussion(delivery, None, cx));
                }),
            );
            if can_be_reviewed_again(delivery) {
                row(
                    "delivery-review",
                    IconName::Refresh,
                    tr!("Relire à nouveau", "Review again"),
                    Box::new(|this, delivery, _, cx| this.review_again(delivery, cx)),
                );
            }
        }
        if is_free {
            rows.extend(Self::awaiting_rows(delivery, palette, cx));
        }
        rows.extend(Self::link_rows(delivery, palette, cx));
        Some(context_menu(*at, &self.focus, palette, cx, Self::close_menus, rows))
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
        let verdict = delivery.assigned.as_ref().and_then(|assigned| assigned.verdict);
        let picked = delivery.clone();
        let again = can_be_reviewed_again(delivery).then(|| {
            call_pill(
                &key,
                tr!("Relire à nouveau", "Review again"),
                Pill::Quiet,
                store,
                palette,
                cx.listener(move |this, _, _, cx| this.review_again(&picked, cx)),
            )
        });
        let picked = delivery.clone();
        let is_discussing = self.is_discussing(delivery, cx);
        let discuss = bare_pill(
            "delivery-discussion",
            "Discussion",
            Pill::Quiet,
            store.is_pending(&key),
            palette,
            cx.listener(move |this, _, _, cx| this.toggle_discussion(&picked, cx)),
        )
        .when(is_discussing, |pill| pill.bg(palette.selected))
        .aria_expanded(is_discussing)
        .child(Icon::new(IconName::Chat))
        .child("Discussion")
        .when(store.is_discussion_unread(delivery, cx), |pill| {
            pill.child(dot(8.0, palette.accent))
                .tooltip(tip(tr!("Atlas a répondu", "Atlas answered")))
        });
        let picked = delivery.clone();
        let feedback = delivery.has_feedback.then(|| {
            call_pill(
                &key,
                tr!("Traiter les retours", "Handle the feedback"),
                Pill::Quiet,
                store,
                palette,
                cx.listener(move |this, _, _, cx| this.handle_feedback(&picked, cx)),
            )
        });
        let approve = self.approve_button(delivery, palette, cx);
        let picked = delivery.clone();
        let advance = if delivery.has_conflicts && delivery.assigned.is_none() {
            // No forge merges it before that.
            call_pill(
                &key,
                tr!("Résoudre les conflits", "Resolve the conflicts"),
                Pill::Accent,
                store,
                palette,
                cx.listener(move |this, _, _, cx| this.resolve_conflicts(&picked, cx)),
            )
        } else {
            // What still waits for something may be merged, but not by a habit of the hand.
            let (label, look) = if is_mergeable(delivery) {
                (tr!("Merger", "Merge"), Pill::Accent)
            } else {
                (tr!("Merger quand même", "Merge anyway"), Pill::Danger)
            };
            call_pill(
                &key,
                label,
                look,
                store,
                palette,
                cx.listener(move |this, _, _, cx| {
                    let key = call_key(&picked);
                    this.merge(std::slice::from_ref(&picked), key, cx);
                }),
            )
        };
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
                            .child(div().min_w_0().truncate().text_color(palette.subtle).child(kind))
                            .children(verdict.map(|verdict| {
                                div()
                                    .flex_none()
                                    .text_color(palette.subtle)
                                    .child(verdict_label(verdict))
                            })),
                    ),
            )
            .children(feedback)
            .children(again)
            .child(discuss)
            .child(approve)
            .child(advance)
            .child(
                div()
                    .relative()
                    .child(more)
                    .children(self.is_menu_open.then(|| self.menu(delivery, palette, cx))),
            );
        let triage = self.triage_bar(delivery, palette, cx);
        div()
            .flex_none()
            .border_b_1()
            .border_color(palette.line)
            .child(drag_area(bar.pb_2(), "delivery-header", window, cx))
            .child(triage)
            .into_any_element()
    }

    /// The place of the report, then of the files, while they are read.
    fn reading(palette: &Palette) -> (Div, Div) {
        let lines = |widths: &[f32]| {
            let lines = widths.iter().map(|width| skeleton(relative(*width), 12.0, palette));
            div().flex().flex_col().gap_3().children(lines)
        };
        let frame = || {
            div()
                .rounded(px(18.0))
                .border_1()
                .border_color(palette.line)
                .overflow_hidden()
        };
        let report = div()
            .flex()
            .flex_col()
            .gap_6()
            .child(frame().p_5().child(lines(&[0.3, 1.0, 0.8])))
            .child(lines(&[0.25, 0.95, 0.9, 0.6]));
        let file = |widths: &[f32]| {
            frame()
                .child(
                    div()
                        .flex()
                        .h(px(44.0))
                        .items_center()
                        .px_4()
                        .border_b_1()
                        .border_color(palette.line)
                        .child(skeleton(relative(0.35), 12.0, palette)),
                )
                .child(lines(widths).p_4())
        };
        let files = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading(tr!("Changements", "Changes")))
            .child(file(&[0.5, 0.7, 0.62, 0.4, 0.55]))
            .child(file(&[0.45, 0.66, 0.3]));
        (report, files)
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
        let approval = delivery.approval.map(|approval| match approval {
            DeliveryApproval::User => chip(
                IconName::Check,
                if delivery.is_approved_on_forge {
                    tr!("Approuvée par vous", "Approved by you")
                } else {
                    tr!(
                        "Approuvée par vous, dans Atlas seulement",
                        "Approved by you, in Atlas only"
                    )
                },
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
        let approvers = approvers_label(delivery).map(|label| {
            let fill = palette.success.opacity(0.12);
            chip(IconName::Check, label, fill, palette.success_text)
        });
        let answered = (delivery.awaiting == Some(AwaitingState::Answered)).then(|| {
            chip(
                IconName::Chat,
                tr!("Retour reçu", "Answer received"),
                palette.accent_wash,
                palette.accent_text,
            )
        });
        let project = &delivery.project;
        let place = match &delivery.target_branch {
            Some(target) => tr!("{project}, vers {target}", "{project}, into {target}"),
            None => project.clone(),
        };
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(chip(IconName::Folder, place, palette.bubble, palette.subtle))
            .children(delivery.assigned.as_ref().map(|assigned| {
                chip(
                    IconName::Eye,
                    tr!("Attribuée à vous, {}", "Assigned to you, {}", by_author(assigned)),
                    palette.bubble,
                    palette.subtle,
                )
            }))
            .children(delivery.blocker.clone().map(|text| {
                if delivery.has_conflicts {
                    let fill = palette.blocked.opacity(0.14);
                    chip(IconName::Warning, text, fill, palette.blocked_text)
                } else {
                    chip(IconName::Clock, text, palette.waiting_wash, palette.waiting_text)
                }
            }))
            .children(approval)
            .children(approvers)
            .children(answered)
    }

    pub(super) fn sheet(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let read = store
            .delivery
            .as_ref()
            .filter(|read| read.url == delivery.url)
            .and_then(|read| read.detail.as_ref());
        let said = |text: String, color| div().text_size(text::BODY).text_color(color).child(text);
        let detail = read.and_then(|read| read.as_ref().ok()).map(AsRef::as_ref);
        let jobs = store.jobs.as_ref().filter(|read| read.url == delivery.url);
        let jobs = jobs.and_then(|read| read.jobs.as_ref());
        let mut awaited = None;
        let changes = match read {
            Some(Ok(detail)) => self.changes(delivery, detail, palette, cx),
            Some(Err(reason)) => said(reason.clone(), palette.blocked_text),
            None => {
                let (report, files) = Self::reading(palette);
                awaited = Some(report);
                files
            }
        };
        let failure = store.failure(
            &call_key(delivery),
            tr!("L'action n'a pas abouti.", "The action did not go through."),
        );
        // The reason of the risk comes with the rest: until then its place holds a skeleton.
        let risk = awaited.is_none().then(|| risk_card(delivery, detail, palette));
        let report = div()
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
                    .child(self.title(delivery, cx)),
            )
            .child(Self::notes(delivery, palette))
            .children(self.change_card(delivery, palette, cx))
            .children(risk.flatten())
            .children(awaited)
            .children(detail.map_or_else(Vec::new, |detail| self.main_sections(detail, palette, cx)))
            .children(detail.and_then(|detail| captures(&detail.captures, palette)))
            .children(detail.and_then(|detail| self.findings(delivery, detail, palette, cx)))
            .children(self.human_review(delivery, detail, palette, cx))
            .child(pipeline_card(jobs, delivery.pipeline, store.now, palette))
            .children(detail.and_then(|detail| self.environment(delivery, detail, palette, cx)))
            .children(detail.and_then(|detail| self.details(detail, palette, cx)));
        div()
            .flex()
            .flex_col()
            .gap_8()
            .child(report)
            .child(div().mx_auto().w_full().max_w(px(CHANGES_WIDTH)).child(changes))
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
