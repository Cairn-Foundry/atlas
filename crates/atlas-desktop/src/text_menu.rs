// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The menu of a right click wherever nothing has its own: what can be done with the text under the
//! pointer, else where to go. One for the whole window, opened from any element.

use std::rc::Rc;

use adret::components::text_input::{self, TextInput};
use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::base::TextSelection;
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

/// For a text that is only read: with nothing picked in the window, all of it is copied.
pub fn reading_rows(focus: &FocusHandle) -> Vec<Row> {
    let target = focus.clone();
    let copy = Row::new("menu-copy", IconName::Copy, tr!("Copier", "Copy"), move |window, cx| {
        target.focus(window, cx);
        if !TextSelection::has_selection(window, cx) {
            target.dispatch_action(&input::SelectAll, window, cx);
        }
        target.dispatch_action(&input::Copy, window, cx);
    });
    vec![copy, select_all(focus, input::SelectAll)]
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

#[cfg(test)]
mod tests {
    use gpui_kit::{Modifiers, Styled as _, TestAppContext, VisualTestContext, point, px};

    use super::*;
    use crate::factory::tests::loaded;
    use crate::markdown::markdown;
    use crate::store::{Section, Store};

    /// Two texts to read and a field, one under the other, under the menu of the window.
    struct Texts {
        store: Entity<Store>,
        field: Entity<TextInput>,
        menu: Entity<TextMenu>,
    }

    impl Render for Texts {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let text =
                |id: &'static str, text: &str| div().h(px(100.0)).child(markdown(id, text, &[], &[], &self.store));
            div()
                .size_full()
                .child(text("one", "First words"))
                .child(text("two", "Second words"))
                .child(field(&self.field))
                .child(self.menu.clone())
        }
    }

    /// Opens the menu there, then picks its row of that rank.
    fn pick(at: (f32, f32), rank: u8, cx: &mut VisualTestContext) -> Option<String> {
        let position = point(px(at.0), px(at.1));
        cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
        let row = point(px(at.0 + 30.0), px(at.1 + 32.0 + 40.0 * f32::from(rank)));
        cx.simulate_click(row, Modifiers::default());
        cx.run_until_parked();
        cx.read_from_clipboard().and_then(|item| item.text())
    }

    #[gpui_kit::test]
    fn copies_what_is_picked_else_the_whole_text(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            crate::theme::show(false, cx);
        });
        let store = cx.new(|_| Store::showing(loaded(), Section::Channels, None));
        let window = cx.add_window(|window, cx| {
            let texts = cx.new(|cx| Texts {
                store,
                field: cx.new(|cx| TextInput::new("Field", cx)),
                menu: TextMenu::install(cx),
            });
            texts.update(cx, |texts, cx| {
                texts.field.update(cx, |field, cx| field.set_text("typed", cx));
            });
            gpui_kit::base::Root::new(texts, window, cx)
        });
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();

        assert_eq!(pick((20.0, 110.0), 0, cx).as_deref(), Some("Second words"));

        let (from, to) = (point(px(1.0), px(10.0)), point(px(600.0), px(10.0)));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(pick((20.0, 110.0), 0, cx).as_deref(), Some("First words"));

        // The rows of a field: cut, copy, paste, select all.
        pick((20.0, 212.0), 3, cx);
        assert_eq!(pick((20.0, 212.0), 1, cx).as_deref(), Some("typed"));
    }
}
