// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is used of the Claude subscription: a ring on the rail, and what it opens.

use adret::theme::ActiveTheme as _;
use atlas_i18n::tr;
use chrono::{DateTime, Utc};
use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, deferred, div, prelude::FluentBuilder, px, relative,
};

use crate::format;
use crate::icons;
use crate::model::QuotaWindow;
use crate::shell::RAIL_SLOT;
use crate::store::Store;
use crate::theme::{Palette, text};
use crate::ui::{KeyboardStop as _, tip};

const SIDE: f32 = 36.0;
const CARD_WIDTH: f32 = 288.0;

pub struct QuotaMeter {
    store: Entity<Store>,
    is_open: bool,
    focus: FocusHandle,
}

/// The window while it runs: once reset, what it held means nothing.
fn running(window: Option<&QuotaWindow>, now: DateTime<Utc>) -> Option<&QuotaWindow> {
    window.filter(|window| format::parse_date(&window.resets_at).is_some_and(|resets_at| resets_at > now))
}

#[expect(clippy::cast_precision_loss, reason = "a percentage")]
fn share(percent: u32) -> f32 {
    percent.min(100) as f32 / 100.0
}

fn window_row(name: String, window: Option<&QuotaWindow>, now: DateTime<Utc>, palette: &Palette) -> Div {
    let head = |value: String| {
        div()
            .flex()
            .justify_between()
            .font_weight(FontWeight::SEMIBOLD)
            .child(name)
            .child(value)
    };
    let note = |text: String| {
        div()
            .text_size(text::SMALL)
            .line_height(px(16.0))
            .text_color(palette.subtle)
            .child(text)
    };
    let row = div().flex().flex_col().gap(px(6.0)).text_size(text::LABEL);
    let Some(window) = window else {
        return row.child(head(tr!("Inconnu", "Unknown"))).child(note(tr!(
            "Claude Code le donne après la première réponse d'un agent",
            "Claude Code tells it after the first answer of an agent"
        )));
    };
    let bar = div()
        .relative()
        .h(px(6.0))
        .rounded_full()
        .bg(palette.bubble_hover)
        .child(
            div()
                .h_full()
                .rounded_full()
                .bg(palette.accent)
                .w(relative(share(window.used_percent))),
        )
        .child(
            div()
                .absolute()
                .top(px(-3.0))
                .left(relative(share(window.limit_percent)))
                .w(px(2.0))
                .h(px(12.0))
                .bg(palette.foreground),
        );
    let time = format::coming_time(&window.resets_at, now);
    row.child(head(format!("{} %", window.used_percent)))
        .child(bar)
        .child(note(tr!("Remise à zéro {time}", "Resets {time}")))
}

impl QuotaMeter {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            is_open: false,
            focus: cx.focus_handle(),
        }
    }

    fn card(&self, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let (quota, now) = (&store.factory.quota, store.now);
        let card = div()
            .id("quota-card")
            .occlude()
            .track_focus(&self.focus)
            .absolute()
            .left(px(RAIL_SLOT + 20.0))
            .bottom(px(-60.0))
            .flex()
            .flex_col()
            .gap_4()
            .w(px(CARD_WIDTH))
            .rounded(px(22.0))
            .bg(palette.background)
            .p_5()
            .shadow(vec![cx.theme().shadow_float()])
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.is_open = false;
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.is_open = false;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .text_size(text::PROSE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Utilisation", "Usage")),
            )
            .child(window_row(
                tr!("5 heures", "5 hours"),
                running(quota.five_hour.as_ref(), now),
                now,
                palette,
            ))
            .child(window_row(
                tr!("7 jours", "7 days"),
                running(quota.week.as_ref(), now),
                now,
                palette,
            ))
            .child(
                div()
                    .text_size(text::SMALL)
                    .line_height(px(16.0))
                    .text_color(palette.subtle)
                    .child(tr!(
                        "Le trait marque la limite de l'autonomie. Vos demandes passent toujours.",
                        "The mark is the limit of the autonomy. What you ask always goes through."
                    )),
            );
        deferred(card).with_priority(1).into_any_element()
    }
}

impl Render for QuotaMeter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let store = self.store.read(cx);
        let (quota, now) = (&store.factory.quota, store.now);
        let shown = running(quota.five_hour.as_ref(), now).or(running(quota.week.as_ref(), now));
        let shares = shown.map(|window| (share(window.used_percent), share(window.limit_percent)));
        let is_open = self.is_open;
        let label = tr!("Utilisation du quota Claude", "Usage of the Claude quota");
        let hover = palette.bubble;
        let ring = div()
            .id("quota-ring")
            .flex()
            .size(px(RAIL_SLOT))
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .text_size(text::TINY)
            .font_weight(FontWeight::BOLD)
            .keyboard_stop(&palette)
            .aria_label(label.clone())
            .when(!is_open, |ring| ring.tooltip(tip(label)))
            .child(
                div()
                    .relative()
                    .flex()
                    .size(px(SIDE))
                    .items_center()
                    .justify_center()
                    .child(icons::ring(
                        SIDE,
                        shares,
                        palette.accent,
                        palette.bubble_hover,
                        palette.foreground,
                    ))
                    .child(shown.map_or_else(|| "?".to_owned(), |window| window.used_percent.to_string())),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.is_open = !this.is_open;
                if this.is_open {
                    this.focus.focus(window, cx);
                }
                cx.notify();
            }));
        div()
            .relative()
            .child(ring)
            .children(is_open.then(|| self.card(&palette, cx)))
    }
}
