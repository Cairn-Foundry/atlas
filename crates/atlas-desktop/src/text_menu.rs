// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The menu of a right click wherever nothing has its own: what can be done with the text under the
//! pointer, else where to go. One for the whole window, opened from any element.

use std::rc::Rc;

use adret::components::text_input::{self, TextInput};
use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::component::input;
use gpui_kit::{
    Action, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _, Global, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, Window, div,
};

use crate::theme::Palette;
use crate::ui::{context_menu, menu_row};

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Row {
    id: &'static str,
    icon: IconName,
    label: String,
    act: Act,
}

impl Row {
    pub fn new(id: &'static str, icon: IconName, label: String, act: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self {
            id,
            icon,
            label,
            act: Rc::new(act),
        }
    }
}

struct Shown {
    at: Point<Pixels>,
    rows: Vec<Row>,
    /// What had the focus before, to give it back.
    previous: Option<FocusHandle>,
}

pub struct TextMenu {
    shown: Option<Shown>,
    focus: FocusHandle,
}

struct Current(Entity<TextMenu>);

impl Global for Current {}

impl TextMenu {
    /// The menu of the window, which draws it over everything else.
    pub fn install(cx: &mut App) -> Entity<Self> {
        let menu = cx.new(|cx| Self {
            shown: None,
            focus: cx.focus_handle(),
        });
        cx.set_global(Current(menu.clone()));
        menu
    }
}

pub fn open(at: Point<Pixels>, rows: Vec<Row>, window: &mut Window, cx: &mut App) {
    let Some(menu) = cx.try_global::<Current>().map(|current| current.0.clone()) else {
        return;
    };
    cx.stop_propagation();
    menu.update(cx, |menu, cx| {
        let previous = window.focused(cx).filter(|focus| *focus != menu.focus);
        menu.shown = Some(Shown { at, rows, previous });
        menu.focus.focus(window, cx);
        cx.notify();
    });
}

/// A row that runs an action of the text that has `focus`.
fn on_text(id: &'static str, icon: IconName, label: String, focus: &FocusHandle, action: impl Action + 'static) -> Row {
    let focus = focus.clone();
    Row::new(id, icon, label, move |window, cx| {
        focus.focus(window, cx);
        focus.dispatch_action(&action, window, cx);
    })
}

fn copy(focus: &FocusHandle, action: impl Action + 'static) -> Row {
    on_text("menu-copy", IconName::Copy, tr!("Copier", "Copy"), focus, action)
}

fn paste(focus: &FocusHandle, action: impl Action + 'static) -> Row {
    on_text("menu-paste", IconName::File, tr!("Coller", "Paste"), focus, action)
}

fn cut(focus: &FocusHandle, action: impl Action + 'static) -> Row {
    on_text("menu-cut", IconName::Minus, tr!("Couper", "Cut"), focus, action)
}

fn select_all(focus: &FocusHandle, action: impl Action + 'static) -> Row {
    let label = tr!("Tout sélectionner", "Select all");
    on_text("menu-select-all", IconName::Type, label, focus, action)
}

/// For a text that is only read.
pub fn reading_rows(focus: &FocusHandle) -> Vec<Row> {
    vec![copy(focus, input::Copy), select_all(focus, input::SelectAll)]
}

/// For the terminal, where nothing can be cut.
pub fn terminal_rows(focus: &FocusHandle) -> Vec<Row> {
    vec![
        copy(focus, input::Copy),
        paste(focus, input::Paste),
        select_all(focus, input::SelectAll),
    ]
}

/// For the field of a thread.
pub fn writing_rows(focus: &FocusHandle) -> Vec<Row> {
    vec![
        cut(focus, input::Cut),
        copy(focus, input::Copy),
        paste(focus, input::Paste),
        select_all(focus, input::SelectAll),
    ]
}

/// A field, with its menu.
pub fn field(field: &Entity<TextInput>) -> Div {
    let target = field.clone();
    div()
        .child(field.clone())
        .on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
            let focus = target.focus_handle(cx);
            focus.focus(window, cx);
            let rows = vec![
                cut(&focus, text_input::Cut),
                copy(&focus, text_input::Copy),
                paste(&focus, text_input::Paste),
                select_all(&focus, text_input::SelectAll),
            ];
            open(event.position, rows, window, cx);
        })
}

impl Render for TextMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let menu = self.shown.as_ref().map(|shown| {
            let rows = shown.rows.iter().map(|row| {
                let act = Rc::clone(&row.act);
                let chosen = cx.listener(move |this, _, window, cx| {
                    if let Some(previous) = this.shown.take().and_then(|shown| shown.previous) {
                        previous.focus(window, cx);
                    }
                    act(window, cx);
                    cx.notify();
                });
                menu_row(
                    row.id,
                    row.icon,
                    row.label.clone(),
                    palette.foreground,
                    &palette,
                    chosen,
                )
            });
            let close = |this: &mut Self, _: &mut Context<Self>| this.shown = None;
            context_menu(shown.at, &self.focus, &palette, cx, close, rows)
        });
        div().children(menu)
    }
}
