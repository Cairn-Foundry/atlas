// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A card of the thread over the whole window, and the way to the ones before and after it.

use std::sync::Arc;

use adret::icon::IconName;
use adret::theme::ActiveTheme as _;
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div,
    point, prelude::FluentBuilder, px,
};

use super::Thread;
use crate::icons::{self, icon};
use crate::model::ChatMessage;
use crate::theme::{Palette, text};
use crate::thread_card::ZOOMED_WIDTH;
use crate::ui::{KeyboardStop as _, round_button, tip};

pub(super) struct Zoom {
    message_id: String,
    focus: FocusHandle,
    /// What had the focus before, to give it back.
    previous: Option<FocusHandle>,
    scroll: ScrollHandle,
}

impl Thread {
    /// The messages of the thread that show a card.
    fn cards_in_order<'a>(&self, cx: &'a Context<Self>) -> Vec<&'a Arc<ChatMessage>> {
        let factory = &self.store.read(cx).factory;
        let messages = factory.thread(&self.key).map_or(&[][..], |thread| &thread.messages);
        messages
            .iter()
            .filter(|message| super::has_card(message, factory))
            .collect()
    }

    pub(super) fn is_zoomed_on(&self, message_id: &str) -> bool {
        self.zoom.as_ref().is_some_and(|zoom| zoom.message_id == message_id)
    }

    pub(super) fn zoom_on(&mut self, message_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = Zoom {
            message_id: message_id.to_owned(),
            focus: cx.focus_handle(),
            previous: window.focused(cx),
            scroll: ScrollHandle::new(),
        };
        zoom.focus.focus(window, cx);
        self.zoom = Some(zoom);
        cx.notify();
    }

    fn close_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self.zoom.take().and_then(|zoom| zoom.previous) {
            previous.focus(window, cx);
        }
        cx.notify();
    }

    /// Goes to the card before or after, and stays on the last one at either end.
    fn turn(&mut self, is_forward: bool, cx: &mut Context<Self>) {
        let cards = self.cards_in_order(cx);
        let place = cards.iter().position(|message| self.is_zoomed_on(&message.id));
        let next = place.and_then(|place| {
            if is_forward {
                place.checked_add(1)
            } else {
                place.checked_sub(1)
            }
        });
        let next = next.and_then(|next| cards.get(next)).map(|message| message.id.clone());
        if let (Some(zoom), Some(next)) = (&mut self.zoom, next) {
            zoom.message_id = next;
            zoom.scroll.set_offset(point(px(0.0), px(0.0)));
            cx.notify();
        }
    }

    /// The way to see a card over the window, beside it in the thread.
    pub(super) fn zoom_button(&self, message_id: &str, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let (id, strong, hover) = (message_id.to_owned(), palette.foreground, palette.bubble);
        let label = tr!("Agrandir", "Enlarge");
        div()
            .id(SharedString::from(format!("enlarge:{message_id}")))
            .flex()
            .flex_none()
            // At the head of the card: the middle of a long one may be out of sight.
            .self_start()
            .mt_2()
            .size(px(32.0))
            .items_center()
            .justify_center()
            .rounded_full()
            .text_color(palette.muted_foreground)
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(label.clone())
            .tooltip(tip(label))
            .hover(move |style| style.bg(hover).text_color(strong))
            .on_click(cx.listener(move |this, _, window, cx| this.zoom_on(&id, window, cx)))
            .child(icon(icons::EXPAND, 15.0))
            .into_any_element()
    }

    pub(super) fn zoomed(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let zoom = self.zoom.as_ref()?;
        let cards = self.cards_in_order(cx);
        let place = cards.iter().position(|message| message.id == zoom.message_id)?;
        let card = self.card(cards[place], true, palette, cx)?;
        let turn = |id: &'static str, name, label: String, is_forward: bool, is_kept: bool| {
            round_button(
                id,
                name,
                label,
                32.0,
                palette,
                cx.listener(move |this, _, _, cx| this.turn(is_forward, cx)),
            )
            .when(!is_kept, |button| button.opacity(0.4))
        };
        let (number, count) = (place + 1, cards.len());
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .rounded(px(24.0))
            .bg(palette.background)
            .p_2()
            .text_size(text::LABEL)
            .font_weight(FontWeight::MEDIUM)
            .when(count > 1, |bar| {
                bar.child(turn(
                    "card-before",
                    IconName::CaretLeft,
                    tr!("Carte précédente", "Previous card"),
                    false,
                    place > 0,
                ))
                .child(div().px_1().child(tr!("{number} sur {count}", "{number} of {count}")))
                .child(turn(
                    "card-after",
                    IconName::CaretRight,
                    tr!("Carte suivante", "Next card"),
                    true,
                    number < count,
                ))
            })
            .child(round_button(
                "close-card",
                IconName::Close,
                tr!("Fermer", "Close"),
                32.0,
                palette,
                cx.listener(|this, _, window, cx| this.close_zoom(window, cx)),
            ));
        let card = div()
            .w_full()
            .max_w(px(ZOOMED_WIDTH))
            .block_mouse_except_scroll()
            .child(card);
        let sheet = div()
            .id("card-sheet")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&zoom.scroll)
            .child(
                div()
                    .flex()
                    .min_h_full()
                    .w_full()
                    .items_center()
                    .justify_center()
                    .px_8()
                    .pb_8()
                    .child(card),
            );
        let viewport = window.viewport_size();
        let layer = div()
            .id("card-layer")
            .occlude()
            .track_focus(&zoom.focus)
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .w(viewport.width)
            .h(viewport.height)
            .pt_8()
            .bg(cx.theme().scrim)
            .text_color(palette.foreground)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_zoom(window, cx)),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let is_on_layer = this.zoom.as_ref().is_some_and(|zoom| zoom.focus.is_focused(window));
                match event.keystroke.key.as_str() {
                    "escape" => this.close_zoom(window, cx),
                    // Elsewhere, such as in a field of the card, they move the caret.
                    "left" | "up" if is_on_layer => this.turn(false, cx),
                    "right" | "down" if is_on_layer => this.turn(true, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(bar.block_mouse_except_scroll())
            .child(sheet);
        let over = deferred(anchored().position(point(px(0.0), px(0.0))).child(layer)).with_priority(2);
        Some(over.into_any_element())
    }
}
