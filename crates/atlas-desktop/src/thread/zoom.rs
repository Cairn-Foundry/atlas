// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cards of the thread, whole and one under the other, in the place of its messages.

use std::sync::Arc;

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, Context, Div, FocusHandle, Focusable as _, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ListAlignment, ListOffset, ListState, ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled,
    Window, div, list, prelude::FluentBuilder, px,
};

use super::Thread;
use crate::icons::{self, icon};
use crate::model::ChatMessage;
use crate::theme::{Palette, text};
use crate::thread_card::ZOOMED_WIDTH;
use crate::ui::{KeyboardStop as _, quiet_button};

const OVERDRAW: f32 = 600.0;
/// The way back and the arrows, above the cards.
const BAR_HEIGHT: f32 = 56.0;

pub(super) struct Zoom {
    /// The message whose card the arrows start from.
    message_id: String,
    /// The messages of `list`.
    message_ids: Vec<String>,
    list: ListState,
    focus: FocusHandle,
    /// What had the focus before, to give it back.
    previous: Option<FocusHandle>,
}

impl Zoom {
    fn place(&self) -> Option<usize> {
        self.message_ids.iter().position(|id| *id == self.message_id)
    }

    #[cfg(test)]
    pub(super) fn shown_id(&self) -> &str {
        &self.message_id
    }

    fn show(&mut self, place: usize) {
        self.message_id.clone_from(&self.message_ids[place]);
        self.list.scroll_to(ListOffset {
            item_ix: place,
            offset_in_item: px(0.0),
        });
    }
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

    pub(super) fn zoom_on(&mut self, message_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW)).measure_all();
        let thread = cx.weak_entity();
        list.set_scroll_handler(move |event, _, cx| {
            let first = event.visible_range.start;
            let _ = thread.update(cx, |thread, cx| {
                // The arrows go on from what is read.
                if let Some(zoom) = &mut thread.zoom
                    && let Some(id) = zoom.message_ids.get(first)
                {
                    zoom.message_id.clone_from(id);
                }
                cx.notify();
            });
        });
        let zoom = Zoom {
            message_id: message_id.to_owned(),
            message_ids: Vec::new(),
            list,
            focus: cx.focus_handle(),
            previous: window.focused(cx),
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

    /// Keeps the list on the cards of the thread, which come and go while it is open.
    pub(super) fn follow_zoom(&mut self, cx: &Context<Self>) {
        if self.zoom.is_none() {
            return;
        }
        let cards = self.cards_in_order(cx);
        let ids: Vec<String> = cards.iter().map(|message| message.id.clone()).collect();
        let Some(zoom) = &mut self.zoom else { return };
        if zoom.message_ids == ids {
            return;
        }
        let known = zoom.message_ids.len();
        let is_longer = known > 0 && ids.starts_with(&zoom.message_ids);
        let added = ids.len() - known.min(ids.len());
        zoom.message_ids = ids;
        if is_longer {
            zoom.list.splice(known..known, added);
            return;
        }
        zoom.list.reset(zoom.message_ids.len());
        match zoom.place() {
            Some(place) => zoom.show(place),
            None => self.zoom = None,
        }
    }

    /// Goes to the card before or after, and stays on the last one at either end.
    fn turn(&mut self, is_forward: bool, cx: &mut Context<Self>) {
        let Some(zoom) = &mut self.zoom else { return };
        let next = zoom.place().and_then(|place| {
            if is_forward {
                place.checked_add(1)
            } else {
                place.checked_sub(1)
            }
        });
        if let Some(next) = next.filter(|next| *next < zoom.message_ids.len()) {
            zoom.show(next);
            cx.notify();
        }
    }

    /// Whether the user writes in a field of a card, where the arrows move the caret.
    fn is_writing_on_a_card(&self, window: &Window, cx: &Context<Self>) -> bool {
        let mut fields = self.cards.values().filter_map(|held| held.changes.as_ref());
        fields.any(|field| field.focus_handle(cx).is_focused(window))
    }

    fn press(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let is_writing = self.is_writing_on_a_card(window, cx);
        let page = self
            .zoom
            .as_ref()
            .map(|zoom| zoom.list.viewport_bounds().size.height * 0.85);
        let scroll = |this: &Self, is_forward: bool| {
            if let Some((zoom, page)) = this.zoom.as_ref().zip(page) {
                zoom.list.scroll_by(if is_forward { page } else { -page });
            }
        };
        match event.keystroke.key.as_str() {
            "escape" => self.close_zoom(window, cx),
            "left" | "up" if !is_writing => self.turn(false, cx),
            "right" | "down" if !is_writing => self.turn(true, cx),
            "pageup" if !is_writing => scroll(self, false),
            "pagedown" if !is_writing => scroll(self, true),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The way to see a card whole and wide, beside it in the thread.
    pub(super) fn zoom_button(&self, message_id: &str, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let id = message_id.to_owned();
        quiet_button(
            SharedString::from(format!("enlarge:{message_id}")),
            icon(icons::EXPAND, 15.0),
            tr!("Agrandir", "Enlarge"),
            32.0,
            palette,
        )
        // At the head of the card: the middle of a long one may be out of sight.
        .self_start()
        .mt_2()
        .on_click(cx.listener(move |this, _, window, cx| this.zoom_on(&id, window, cx)))
        .into_any_element()
    }

    /// A card of the list, which shows `height` of them at once.
    fn zoomed_card(&self, index: usize, height: Pixels, cx: &Context<Self>) -> AnyElement {
        let palette = Palette::of(cx);
        let cards = self.cards_in_order(cx);
        let card = cards
            .get(index)
            .and_then(|message| self.card(message, true, &palette, cx));
        // With room under the last one, any card can be brought to the top.
        let is_last = cards.len() > 1 && index + 1 == cards.len();
        div()
            .w_full()
            .px(self.margin())
            .pb_5()
            .when(is_last, |row| row.min_h(height))
            .child(div().mx_auto().w_full().max_w(px(ZOOMED_WIDTH)).children(card))
            .into_any_element()
    }

    /// The cards, in the place of the messages; none when no card is enlarged.
    pub(super) fn zoomed(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let zoom = self.zoom.as_ref()?;
        let place = zoom.place()?;
        let (number, count) = (place + 1, zoom.message_ids.len());
        let turn = |id: &'static str, name, label: String, is_forward: bool, can_turn: bool| {
            quiet_button(id, Icon::new(name), label, 32.0, palette)
                .when(!can_turn, |button| button.opacity(0.4))
                .on_click(cx.listener(move |this, _, _, cx| this.turn(is_forward, cx)))
        };
        let strong = palette.foreground;
        let back = div()
            .id("close-card")
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(8.0))
            .text_color(palette.muted_foreground)
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .keyboard_stop(palette)
            .hover(move |style| style.text_color(strong))
            .on_click(cx.listener(|this, _, window, cx| this.close_zoom(window, cx)))
            .child(Icon::new(IconName::CaretLeft))
            .child(tr!("Retour à la discussion", "Back to the discussion"));
        let bar = div()
            .mx_auto()
            .w_full()
            .max_w(px(ZOOMED_WIDTH))
            .flex()
            .items_center()
            .text_size(text::LABEL)
            .child(back)
            .child(div().flex_1())
            .when(count > 1, |bar| {
                bar.child(
                    div()
                        .px_2()
                        .text_color(palette.subtle)
                        .child(tr!("{number} sur {count}", "{number} of {count}")),
                )
                .child(turn(
                    "card-before",
                    IconName::CaretUp,
                    tr!("Carte précédente", "Previous card"),
                    false,
                    place > 0,
                ))
                .child(turn(
                    "card-after",
                    IconName::CaretDown,
                    tr!("Carte suivante", "Next card"),
                    true,
                    number < count,
                ))
            });
        // Until the cards are drawn once, they are about to take the place of the messages.
        let height = match zoom.list.viewport_bounds().size.height {
            height if height > px(0.0) => height,
            _ => self.list.viewport_bounds().size.height - px(BAR_HEIGHT),
        };
        let thread = cx.entity();
        let cards = list(zoom.list.clone(), move |index, _, cx| {
            thread.update(cx, |thread, cx| thread.zoomed_card(index, height, cx))
        });
        let shown = div()
            .track_focus(&zoom.focus)
            .on_key_down(cx.listener(Self::press))
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(BAR_HEIGHT))
                    .px(self.margin())
                    .child(bar),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(cards.size_full())
                    .vertical_scrollbar(&zoom.list),
            );
        Some(shown)
    }
}
