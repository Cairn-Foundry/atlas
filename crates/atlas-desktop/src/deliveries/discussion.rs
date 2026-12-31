// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The conversation about the merge request on the sheet, beside it.

use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Styled, Window, anchored, deferred, div, point, px,
};

use super::DeliveriesView;
use crate::composer::Composer;
use crate::model::DeliveryView;
use crate::preferences::Preferences;
use crate::theme::{Palette, text};
use crate::thread::Thread;
use crate::ui::round_button;

const MIN_WIDTH: f32 = 340.0;
/// The part of the window the panel may take: the merge request stays readable beside it.
const MAX_SHARE: f32 = 0.6;
/// Wider than the line it is on, to be caught without aiming.
const GRIP_WIDTH: f32 = 9.0;

/// The width of the panel in a window that wide.
fn fitting(width: f32, window: Pixels) -> f32 {
    let most = (f32::from(window) * MAX_SHARE).max(MIN_WIDTH);
    width.clamp(MIN_WIDTH, most)
}

/// The panel whose edge is dragged.
#[derive(Debug, Clone, Copy)]
pub(super) struct Resizing {
    from: Pixels,
    from_width: f32,
    width: f32,
}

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

    fn stop_resizing(&mut self, cx: &mut Context<Self>) {
        if let Some(resizing) = self.resizing.take() {
            Preferences::change(cx, |preferences| preferences.discussion_width = resizing.width);
            cx.notify();
        }
    }

    /// Over the whole window while the edge is dragged: the pointer may go faster than the panel.
    pub(super) fn resizing_layer(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        self.resizing?;
        let viewport = window.viewport_size();
        let layer = div()
            .w(viewport.width)
            .h(viewport.height)
            .occlude()
            .cursor_col_resize()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                // Released outside of the window, which tells nothing of it.
                if !event.dragging() {
                    this.stop_resizing(cx);
                    return;
                }
                if let Some(resizing) = &mut this.resizing {
                    let wanted = resizing.from_width + f32::from(resizing.from - event.position.x);
                    resizing.width = fitting(wanted, window.viewport_size().width);
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.stop_resizing(cx)));
        let over = deferred(anchored().position(point(px(0.0), px(0.0))).child(layer)).with_priority(2);
        Some(over.into_any_element())
    }

    pub(super) fn discussion_panel(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> Option<Div> {
        let open = self.discussion.as_ref()?;
        let width = self
            .resizing
            .map_or(Preferences::of(cx).discussion_width, |resizing| resizing.width);
        let width = fitting(width, window.viewport_size().width);
        let line = palette.accent;
        let grip = div()
            .absolute()
            .top_0()
            .left(px(-GRIP_WIDTH / 2.0))
            .w(px(GRIP_WIDTH))
            .h_full()
            .flex()
            .justify_center()
            .cursor_col_resize()
            .group("discussion-grip")
            .child(
                div()
                    .w(px(2.0))
                    .h_full()
                    .group_hover("discussion-grip", move |style| style.bg(line)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    // Else it would begin to select the text under the pointer.
                    cx.stop_propagation();
                    this.resizing = Some(Resizing {
                        from: event.position.x,
                        from_width: width,
                        width,
                    });
                    cx.notify();
                }),
            );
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
                .relative()
                .w(px(width))
                .h_full()
                .border_l_1()
                .border_color(palette.line)
                .occlude()
                .child(header)
                .child(div().flex_1().min_h_0().child(open.thread.clone()))
                .child(div().flex_none().px_4().pt_1().pb_4().child(open.composer.clone()))
                .child(grip),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_never_hides_the_merge_request_nor_itself() {
        assert_eq!(fitting(500.0, px(1400.0)), 500.0);
        assert_eq!(fitting(100.0, px(1400.0)), MIN_WIDTH);
        assert_eq!(fitting(1300.0, px(1000.0)), 600.0);
        // A window too narrow for the share still shows a panel.
        assert_eq!(fitting(500.0, px(400.0)), MIN_WIDTH);
    }
}
