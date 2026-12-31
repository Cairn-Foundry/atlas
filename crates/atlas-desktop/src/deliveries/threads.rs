// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What people wrote on the forge of a merge request: its open threads, answered and resolved from here.

use std::sync::Arc;

use adret::components::text_input::TextInput;
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AppContext as _, Context, Div, Entity, Focusable as _, FontWeight, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, relative,
};

use super::review::{CARD_RADIUS, chip};
use super::{DeliveriesView, heading};
use crate::format;
use crate::markdown::{is_external_link, markdown};
use crate::model::{DeliveryDetail, DeliveryView, ReviewCommentView, ReviewThreadView};
use crate::store::{Call, thread_key};
use crate::text_menu;
use crate::theme::{MONO_FONT, Palette, SANS_FONT, text};
use crate::ui::{KeyboardStop as _, Pill, link, pill, skeleton, tip};

/// Where a thread is drawn: a field is only typed in at one place at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spot {
    Report,
    /// Among the lines it is about.
    Code,
}

/// What the user is answering to a thread.
pub(super) struct Reply {
    thread_id: String,
    spot: Spot,
    field: Entity<TextInput>,
    /// Whether the last call about its thread is this answer, and no earlier one.
    is_sent: bool,
}

impl DeliveriesView {
    /// The open threads of a merge request, once they are read.
    pub(super) fn threads(&self, delivery: &DeliveryView, cx: &Context<Self>) -> Option<Arc<Vec<ReviewThreadView>>> {
        let read = self.store.read(cx).threads.as_ref()?;
        let threads = read.threads.as_ref().filter(|_| read.url == delivery.url)?;
        threads.as_ref().ok().cloned()
    }

    fn start_reply(&mut self, thread_id: &str, spot: Spot, window: &mut Window, cx: &mut Context<Self>) {
        let label = tr!("Votre réponse", "Your answer");
        let field = cx.new(|cx| TextInput::area(label.clone(), 2, cx).placeholder(label));
        field.focus_handle(cx).focus(window, cx);
        self.reply = Some(Reply {
            thread_id: thread_id.to_owned(),
            spot,
            field,
            is_sent: false,
        });
        cx.notify();
    }

    fn send_reply(&mut self, delivery: &DeliveryView, is_resolved: bool, cx: &mut Context<Self>) {
        let Some(reply) = &mut self.reply else { return };
        let words = reply.field.read(cx).text().trim().to_owned();
        if words.is_empty() {
            return;
        }
        reply.is_sent = true;
        let thread_id = reply.thread_id.clone();
        self.store.update(cx, |store, cx| {
            store.answer_thread(delivery, &thread_id, &words, is_resolved, cx);
        });
    }

    /// Lets go of the answer once its thread shows it, or is no longer there.
    pub(super) fn follow_reply(&mut self, delivery: &DeliveryView, cx: &Context<Self>) {
        let Some(reply) = &self.reply else { return };
        let is_taken = self.store.read(cx).call(&thread_key(&reply.thread_id)) == Some(&Call::Done);
        let threads = self.threads(delivery, cx);
        let is_gone = threads.is_some_and(|threads| threads.iter().all(|thread| thread.id != reply.thread_id));
        if (reply.is_sent && is_taken) || is_gone {
            self.reply = None;
        }
    }

    fn comment(&self, id: String, comment: &ReviewCommentView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let author = if comment.is_viewer {
            tr!("Vous", "You")
        } else {
            comment.author.clone()
        };
        let time = comment.created_at.as_deref();
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(text::LABEL)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(author))
                    .children(time.map(|time| {
                        div()
                            .text_color(palette.subtle)
                            .child(format::message_time(time, store.now))
                    })),
            )
            .child(
                markdown(id, &comment.text, &store.factory.agents, &[], &self.store)
                    .text_size(text::BODY)
                    .line_height(px(21.0)),
            )
    }

    fn reply_field(&self, reply: &Reply, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Div {
        let is_pending = self.store.read(cx).is_pending(&thread_key(&reply.thread_id));
        let send = |id: &'static str, label: String, look, is_resolved: bool| {
            let picked = delivery.clone();
            pill(
                id,
                label,
                look,
                is_pending,
                palette,
                cx.listener(move |this, _, _, cx| this.send_reply(&picked, is_resolved, cx)),
            )
        };
        let cancel = pill(
            "cancel-reply",
            tr!("Annuler", "Cancel"),
            Pill::Outline,
            is_pending,
            palette,
            cx.listener(|this, _, _, cx| {
                this.reply = None;
                cx.notify();
            }),
        );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(text_menu::field(&reply.field))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(send("send-reply", tr!("Répondre", "Answer"), Pill::Quiet, false))
                    .child(send(
                        "send-reply-resolve",
                        tr!("Répondre et résoudre", "Answer and resolve"),
                        Pill::Quiet,
                        true,
                    ))
                    .child(cancel),
            )
    }

    /// A thread, with what can be answered to it.
    fn thread(
        &self,
        thread: &ReviewThreadView,
        spot: Spot,
        delivery: &DeliveryView,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let store = self.store.read(cx);
        let key = thread_key(&thread.id);
        let named = |part: &str| format!("{part}:{spot:?}:{}", thread.id);
        let comments = thread.comments.iter().enumerate();
        let comments =
            comments.map(|(index, comment)| self.comment(named(&format!("said-{index}")), comment, palette, cx));
        let reply = self.reply.as_ref();
        let reply = reply.filter(|reply| reply.thread_id == thread.id && reply.spot == spot);
        let action = |part: &str, label: String| link(named(part), label, palette).text_size(text::LABEL);
        let actions = reply.is_none().then(|| {
            let is_pending = store.is_pending(&key);
            let (answered, resolved) = (thread.id.clone(), thread.id.clone());
            let (picked, url) = (delivery.clone(), thread.url.clone());
            div()
                .flex()
                .flex_wrap()
                .gap_4()
                .when(is_pending, |row| {
                    let note = tr!("Envoi à la forge...", "Sending to the forge...");
                    row.child(div().text_size(text::LABEL).text_color(palette.subtle).child(note))
                })
                .when(!is_pending, |row| {
                    let answer = action("answer", tr!("Répondre", "Answer"));
                    let resolve = action("resolve", tr!("Résoudre", "Resolve"));
                    row.child(answer.on_click(
                        cx.listener(move |this, _, window, cx| this.start_reply(&answered, spot, window, cx)),
                    ))
                    .child(resolve.on_click(cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |store, cx| {
                            store.answer_thread(&picked, &resolved, "", true, cx);
                        });
                    })))
                })
                .when(is_external_link(&thread.url), |row| {
                    let open = action("open", tr!("Voir sur la forge", "See on the forge"));
                    row.child(open.on_click(move |_, _, cx| cx.open_url(&url)))
                })
        });
        let failure = store.failure(
            &key,
            tr!(
                "La forge n'a pas pris la réponse.",
                "The forge did not take the answer."
            ),
        );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .children(comments)
            .children(failure.map(|reason| {
                div()
                    .text_size(text::LABEL)
                    .text_color(palette.blocked_text)
                    .child(reason)
            }))
            .children(reply.map(|reply| self.reply_field(reply, delivery, palette, cx)))
            .children(actions)
    }

    /// A thread among the lines it is about.
    pub(super) fn thread_note(
        &self,
        thread: &ReviewThreadView,
        delivery: &DeliveryView,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        div()
            .mx_4()
            .my_2()
            .px_4()
            .py_3()
            .rounded(px(14.0))
            .bg(palette.background)
            .border_1()
            .border_color(palette.accent.opacity(0.35))
            .font_family(SANS_FONT)
            .child(self.thread(thread, Spot::Code, delivery, palette, cx))
    }

    fn thread_card(
        &self,
        thread: &ReviewThreadView,
        delivery: &DeliveryView,
        detail: Option<&DeliveryDetail>,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let place = thread.path.as_ref().map(|path| {
            let is_changed = detail.is_some_and(|detail| detail.files.iter().any(|file| file.path == *path));
            let label = match thread.line {
                Some(line) => format!("{path}:{line}"),
                None => path.clone(),
            };
            let place = div()
                .id(SharedString::from(format!("thread-place:{}", thread.id)))
                .min_w_0()
                .truncate()
                .rounded(px(6.0))
                .font_family(MONO_FONT)
                .text_size(text::SMALL)
                .text_color(palette.subtle)
                .child(label);
            if !is_changed {
                return place;
            }
            let path = path.clone();
            place
                .text_color(palette.accent_text)
                .cursor_pointer()
                .keyboard_stop(palette)
                .tooltip(tip(tr!("Voir dans les changements", "Show in the changes")))
                .hover(gpui_kit::Styled::underline)
                .on_click(cx.listener(move |this, _, window, cx| this.go_to_file(&path, window, cx)))
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(palette.line)
            .children(place.map(|place| div().flex().child(place)))
            .child(self.thread(thread, Spot::Report, delivery, palette, cx))
    }

    /// The threads left open by people, under what the agent found.
    pub(super) fn human_review(
        &self,
        delivery: &DeliveryView,
        detail: Option<&DeliveryDetail>,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let read = self.store.read(cx).threads.as_ref();
        let read = read.filter(|read| read.url == delivery.url)?;
        let title = heading(tr!("Review humaine", "Human review"));
        let column = div().flex().flex_col().gap_3();
        let threads = match &read.threads {
            None => {
                let lines = [0.3, 0.7].map(|width| skeleton(relative(width), 12.0, palette));
                return Some(column.child(title).children(lines));
            }
            Some(Err(reason)) => {
                let reason = div()
                    .text_size(text::BODY)
                    .text_color(palette.blocked_text)
                    .child(reason.clone());
                return Some(column.child(title).child(reason));
            }
            Some(Ok(threads)) => threads,
        };
        if threads.is_empty() {
            let note = div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(text::BODY)
                .text_color(palette.subtle)
                .child(Icon::new(IconName::Chat).color(palette.subtle))
                .child(tr!("Aucun commentaire ouvert", "No open comment"));
            return Some(column.child(title).child(note));
        }
        let count = threads.len();
        let label = match count {
            1 => tr!("1 ouvert", "1 open"),
            _ => tr!("{count} ouverts", "{count} open"),
        };
        let cards = threads
            .iter()
            .map(|thread| self.thread_card(thread, delivery, detail, palette, cx));
        Some(
            column
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(title)
                        .child(chip(label, (palette.accent_text, palette.accent_wash))),
                )
                .children(cards),
        )
    }
}
