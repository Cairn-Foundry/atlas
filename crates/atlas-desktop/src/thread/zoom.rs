// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cards of the thread, whole and one under the other, on a sheet over the window.

use std::sync::Arc;

use adret::icon::IconName;
use adret::theme::ActiveTheme as _;
use atlas_i18n::tr;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, Context, FocusHandle, Focusable as _, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ListAlignment, ListOffset, ListState, MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled,
    Window, anchored, deferred, div, list, point, prelude::FluentBuilder, px,
};

use super::Thread;
use crate::channel_text;
use crate::icons::{self, icon};
use crate::model::ChatMessage;
use crate::theme::{Palette, text};
use crate::thread_card::ZOOMED_WIDTH;
use crate::ui::{KeyboardStop as _, round_button, tip};

/// What the window keeps around the sheet.
const SHEET_MARGIN: f32 = 28.0;
/// What the sheet keeps at each side of its cards.
const SIDE_MARGIN: f32 = 40.0;
const OVERDRAW: f32 = 600.0;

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

    /// Keeps the sheet on the cards of the thread, which come and go while it is open.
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

    /// A card of the sheet, marked when the arrows start from it.
    fn zoomed_card(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let palette = Palette::of(cx);
        let cards = self.cards_in_order(cx);
        let shown = cards.get(index).and_then(|message| {
            let is_current = cards.len() > 1 && self.zoom.as_ref()?.message_id == message.id;
            let card = self.card(message, true, &palette, cx)?;
            Some((is_current, card))
        });
        let Some((is_current, card)) = shown else {
            return div().into_any_element();
        };
        let mark = if is_current {
            palette.accent
        } else {
            gpui_kit::transparent_black()
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(SIDE_MARGIN))
            .pb_6()
            .child(
                div()
                    .flex()
                    .w_full()
                    .max_w(px(ZOOMED_WIDTH + 19.0))
                    .gap_4()
                    .child(div().flex_none().w(px(3.0)).my_4().rounded(px(1.5)).bg(mark))
                    .child(div().flex_1().min_w_0().child(card)),
            )
            .into_any_element()
    }

    pub(super) fn zoomed(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let zoom = self.zoom.as_ref()?;
        let place = zoom.place()?;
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
        let (number, count) = (place + 1, zoom.message_ids.len());
        let channel = self.key.as_ref();
        let title = channel.map_or_else(channel_text::main_title, |id| {
            let channel = self.store.read(cx).factory.channel(id);
            channel.map_or_else(|| "Discussion".to_owned(), |channel| channel_text::title(channel))
        });
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .pl_6()
            .pr_4()
            .py_3()
            .border_b_1()
            .border_color(palette.line)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(text::HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(div().flex_1())
            .when(count > 1, |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .px_1()
                        .text_size(text::LABEL)
                        .text_color(palette.subtle)
                        .child(tr!("Carte {number} sur {count}", "Card {number} of {count}")),
                )
                .child(turn(
                    "card-before",
                    IconName::ArrowUp,
                    tr!("Carte précédente", "Previous card"),
                    false,
                    place > 0,
                ))
                .child(turn(
                    "card-after",
                    IconName::ArrowDown,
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
        let thread = cx.entity();
        let cards = list(zoom.list.clone(), move |index, _, cx| {
            thread.update(cx, |thread, cx| thread.zoomed_card(index, cx))
        });
        let viewport = window.viewport_size();
        let sheet = div()
            .id("card-sheet")
            .occlude()
            .flex()
            .flex_col()
            .size_full()
            .max_w(px(ZOOMED_WIDTH + 4.0 * SIDE_MARGIN))
            .overflow_hidden()
            .rounded(px(22.0))
            .border_1()
            .border_color(palette.line)
            .bg(palette.background)
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .pt_6()
                    .child(cards.size_full())
                    .vertical_scrollbar(&zoom.list),
            );
        let layer = div()
            .id("card-layer")
            .occlude()
            .track_focus(&zoom.focus)
            .flex()
            .justify_center()
            .w(viewport.width)
            .h(viewport.height)
            .p(px(SHEET_MARGIN))
            .bg(cx.theme().scrim)
            .text_color(palette.foreground)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_zoom(window, cx)),
            )
            .on_key_down(cx.listener(Self::press))
            .child(sheet);
        let over = deferred(anchored().position(point(px(0.0), px(0.0))).child(layer)).with_priority(2);
        Some(over.into_any_element())
    }
}
