// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What people wrote on the forge of a merge request: its open threads, answered and resolved from here.

use std::sync::Arc;

use adret::components::text_input::{InputEvent, TextInput};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AppContext as _, Context, Div, Entity, Focusable as _, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
    px, relative,
};

use super::review::{ACT_SIDE, CARD_RADIUS, chip};
use super::{DeliveriesView, heading};
use crate::format;
use crate::markdown::{is_external_link, markdown};
use crate::model::{DeliveryDetail, DeliveryView, ReviewCommentView, ReviewThreadView};
use crate::store::{Call, thread_key};
use crate::text_menu;
use crate::theme::{MONO_FONT, Palette, SANS_FONT, text};
use crate::ui::{KeyboardStop as _, quiet_button, send_button, skeleton, tip};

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

fn reply_label() -> String {
    tr!("Répondre", "Answer")
}

/// The outline of the field that answers a thread, typed in or not.
fn reply_frame(outline: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .min_h(px(40.0))
        .rounded(px(20.0))
        .border_1()
        .border_color(outline)
        .pl_4()
        .pr(px(4.0))
        .py(px(4.0))
}

impl DeliveriesView {
    /// The open threads of a merge request, once they are read.
    pub(super) fn threads(&self, delivery: &DeliveryView, cx: &Context<Self>) -> Option<Arc<Vec<ReviewThreadView>>> {
        let read = self.store.read(cx).threads.as_ref()?;
        let threads = read.threads.as_ref().filter(|_| read.url == delivery.url)?;
        threads.as_ref().ok().cloned()
    }

    fn start_reply(
        &mut self,
        thread_id: &str,
        spot: Spot,
        delivery: &DeliveryView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = cx.new(|cx| {
            TextInput::composer(tr!("Votre réponse", "Your answer"), cx)
                .placeholder(reply_label())
                .bare()
        });
        let picked = delivery.clone();
        cx.subscribe(&field, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submitted) {
                this.send_reply(&picked, false, cx);
            }
            cx.notify();
        })
        .detach();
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
        if words.is_empty() || self.store.read(cx).is_pending(&thread_key(&reply.thread_id)) {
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

    /// What someone said. `acts` are those on the whole thread, at the end of its first line.
    fn comment(
        &self,
        id: String,
        comment: &ReviewCommentView,
        acts: Option<Div>,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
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
                    }))
                    .children(acts.map(|acts| acts.ml_auto())),
            )
            .child(
                markdown(id, &comment.text, &store.factory.agents, &[], &self.store)
                    .text_size(text::BODY)
                    .line_height(px(21.0)),
            )
    }

    fn reply_field(&self, reply: &Reply, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Div {
        let is_pending = self.store.read(cx).is_pending(&thread_key(&reply.thread_id));
        let can_send = !is_pending && !reply.field.read(cx).text().trim().is_empty();
        let (answered, resolved) = (delivery.clone(), delivery.clone());
        let resolve = can_send.then(|| {
            let label = tr!("Répondre et résoudre", "Answer and resolve");
            quiet_button("send-reply-resolve", Icon::new(IconName::Check), label, 30.0, palette)
                .on_click(cx.listener(move |this, _, _, cx| this.send_reply(&resolved, true, cx)))
        });
        let send = send_button(
            "send-reply",
            30.0,
            can_send,
            palette,
            cx.listener(move |this, _, _, cx| this.send_reply(&answered, false, cx)),
        );
        reply_frame(palette.accent)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.reply = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(4.0))
                    .child(text_menu::field(&reply.field)),
            )
            .children(resolve)
            .child(send)
    }

    /// What acts on a whole thread: to resolve it, and to see it where it was written.
    fn thread_acts(
        &self,
        thread: &ReviewThreadView,
        named: &dyn Fn(&str) -> String,
        delivery: &DeliveryView,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let row = div().flex().flex_none().items_center();
        if self.store.read(cx).is_pending(&thread_key(&thread.id)) {
            let note = tr!("Envoi à la forge...", "Sending to the forge...");
            return row.text_color(palette.subtle).child(note);
        }
        let act = |part: &str, icon, label: String| {
            quiet_button(
                SharedString::from(named(part)),
                Icon::new(icon),
                label,
                ACT_SIDE,
                palette,
            )
        };
        let (id, url, picked) = (thread.id.clone(), thread.url.clone(), delivery.clone());
        let reply = self.reply.as_ref().filter(|reply| reply.thread_id == thread.id);
        let has_words = reply.is_some_and(|reply| !reply.field.read(cx).text().trim().is_empty());
        // Resolved from here, the thread would go without the answer being written.
        row.when(!has_words, |row| {
            let resolve = act("resolve", IconName::Check, tr!("Résoudre", "Resolve"));
            row.child(resolve.on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |store, cx| {
                    store.answer_thread(&picked, &id, "", true, cx);
                });
            })))
        })
        .when(is_external_link(&thread.url), |row| {
            let open = act("open", IconName::External, tr!("Voir sur la forge", "See on the forge"));
            row.child(open.on_click(move |_, _, cx| cx.open_url(&url)))
        })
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
        let comments = thread.comments.iter().enumerate().map(|(index, comment)| {
            let acts = (index == 0).then(|| self.thread_acts(thread, &named, delivery, palette, cx));
            self.comment(named(&format!("said-{index}")), comment, acts, palette, cx)
        });
        let reply = self.reply.as_ref();
        let reply = reply.filter(|reply| reply.thread_id == thread.id && reply.spot == spot);
        let field = reply.map_or_else(
            || {
                let (id, picked) = (thread.id.clone(), delivery.clone());
                let hover = palette.muted_foreground;
                // As the field it becomes once pressed.
                reply_frame(palette.line)
                    .id(SharedString::from(named("answer")))
                    .h(px(40.0))
                    .text_size(text::BODY)
                    .text_color(palette.muted_foreground)
                    .cursor_text()
                    .keyboard_stop(palette)
                    .hover(move |style| style.border_color(hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.start_reply(&id, spot, &picked, window, cx)))
                    .child(reply_label())
                    .into_any_element()
            },
            |reply| self.reply_field(reply, delivery, palette, cx).into_any_element(),
        );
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
            .child(field)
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
