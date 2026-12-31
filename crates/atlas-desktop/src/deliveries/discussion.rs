// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The conversation about the merge request on the sheet, beside it.

use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::{
    AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement, ParentElement, Styled, Window, div, px,
};

use super::DeliveriesView;
use crate::composer::Composer;
use crate::model::DeliveryView;
use crate::theme::{Palette, text};
use crate::thread::Thread;
use crate::ui::round_button;

const WIDTH: f32 = 440.0;

/// The thread of a merge request and the field to write in it.
pub(super) struct Discussion {
    channel_id: String,
    thread: Entity<Thread>,
    composer: Entity<Composer>,
}

impl DeliveriesView {
    /// Whether the discussion of this merge request is beside it.
    pub(super) fn is_discussing(&self, delivery: &DeliveryView, cx: &Context<Self>) -> bool {
        let discussed = self.store.read(cx).discussion.as_ref();
        discussed.is_some_and(|(url, _)| *url == delivery.url)
    }

    pub(super) fn toggle_discussion(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let is_open = self.is_discussing(delivery, cx);
        self.store.update(cx, |store, cx| {
            if is_open {
                store.close_discussion(cx);
            } else {
                store.open_discussion(delivery, None, cx);
            }
        });
    }

    /// Makes the panel that the store asks for, with the words another part of the page wants said.
    pub(super) fn follow_discussion(&mut self, delivery: &DeliveryView, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let wanted = store.discussion.as_ref().filter(|(url, _)| *url == delivery.url);
        let Some(channel_id) = wanted.map(|(_, id)| id.clone()) else {
            self.discussion = None;
            return;
        };
        if self
            .discussion
            .as_ref()
            .is_none_or(|open| open.channel_id != channel_id)
        {
            let (store, key) = (self.store.clone(), Some(channel_id.clone()));
            let thread = cx.new(|cx| Thread::new(store.clone(), key.clone(), cx).narrow());
            let composer = cx.new(|cx| Composer::new(store, key, window, cx));
            composer.update(cx, |composer, cx| composer.quote("", window, cx));
            self.discussion = Some(Discussion {
                channel_id,
                thread,
                composer,
            });
        }
        if self.store.read(cx).wanted_words.is_some()
            && let Some(words) = self.store.update(cx, |store, _| store.wanted_words.take())
            && let Some(open) = &self.discussion
        {
            open.composer
                .update(cx, |composer, cx| composer.quote(&words, window, cx));
        }
    }

    pub(super) fn discussion_panel(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let open = self.discussion.as_ref()?;
        let close = round_button(
            "close-discussion",
            IconName::Close,
            tr!("Fermer la discussion", "Close the discussion"),
            32.0,
            palette,
            cx.listener(|this, _, _, cx| this.store.update(cx, |store, cx| store.close_discussion(cx))),
        );
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .pl_5()
            .pr_3()
            .pt_3()
            .child(
                div()
                    .text_size(text::PROSE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Discussion"),
            )
            .child(close);
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .w(px(WIDTH))
                .h_full()
                .border_l_1()
                .border_color(palette.line)
                .occlude()
                .child(header)
                .child(div().flex_1().min_h_0().child(open.thread.clone()))
                .child(div().flex_none().px_4().pt_1().pb_4().child(open.composer.clone())),
        )
    }
}
