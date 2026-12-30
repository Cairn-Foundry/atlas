// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rows, hints and lines the tabs of the settings are made of.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, Bounds, ClickEvent, Div, FontWeight, IntoElement, ParentElement, Pixels, SharedString, Styled,
    TextRun, Window, canvas, div, font, prelude::FluentBuilder, px,
};

use super::{DESCRIPTION_LINES, DESCRIPTION_SIZE};
use crate::theme::{Palette, SANS_FONT, text};
use crate::ui::{ButtonVariant, button};

pub fn muted_line(text: impl Into<SharedString>, palette: &Palette) -> Div {
    div()
        .text_size(text::SMALL)
        .text_color(palette.muted_foreground)
        .child(text.into())
}

pub fn failed_line(
    text: String,
    palette: &Palette,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(muted_line(text, palette).text_color(palette.blocked_text))
        .child(button(
            "retry",
            tr!("Réessayer", "Try again"),
            ButtonVariant::Outline,
            false,
            on_retry,
        ))
}

/// What a tab is about, above its content.
pub(super) fn hint(content: impl IntoElement, palette: &Palette) -> Div {
    div()
        .text_size(text::SMALL)
        .text_color(palette.muted_foreground)
        .child(content)
        .flex_none()
        .border_b_1()
        .border_color(palette.line)
        .px_6()
        .py_3()
}

pub(super) fn note_list(notes: &[String]) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .text_size(text::SMALL)
        .children(notes.iter().map(|note| {
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(div().flex_none().child("\u{2022}"))
                .child(div().min_w_0().child(note.clone()))
        }))
}

/// A setting: its name and what it changes on the left, its control on the right.
pub(super) fn setting_row(
    label: String,
    hint: Div,
    control: Option<AnyElement>,
    is_first: bool,
    palette: &Palette,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_6()
        .py_4()
        .when(!is_first, |row| row.border_t_1().border_color(palette.line))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(text::LABEL)
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                )
                .child(hint),
        )
        .children(control)
}

pub(super) fn change_memory_hint() -> String {
    tr!(
        "Pour changer la mémoire, demandez-le à l'orchestrateur.",
        "To change the memory, ask the orchestrator."
    )
}

/// Notes whether the description of a brick needs more lines than it is given at this width.
pub(super) fn measure_description(
    brick_id: String,
    text: String,
    clamped: Rc<RefCell<HashSet<String>>>,
    view: gpui_kit::EntityId,
) -> impl IntoElement {
    canvas(
        move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let run = TextRun {
                len: text.len(),
                font: font(SANS_FONT),
                color: gpui_kit::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let lines =
                window
                    .text_system()
                    .shape_text(text.into(), DESCRIPTION_SIZE, &[run], Some(bounds.size.width), None);
            let count: usize = lines.map_or(0, |lines| {
                lines.iter().map(|line| line.wrap_boundaries().len() + 1).sum()
            });
            let has_changed = if count > DESCRIPTION_LINES {
                clamped.borrow_mut().insert(brick_id)
            } else {
                clamped.borrow_mut().remove(&brick_id)
            };
            if has_changed {
                cx.defer(move |cx| cx.notify(view));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
}
