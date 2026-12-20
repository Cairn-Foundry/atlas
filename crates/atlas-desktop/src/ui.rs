// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The small controls every view is made of: buttons, dots, rows of a recap, popovers.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::FocusTrapElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, BoxShadow, ClickEvent, Context, Div, ElementId, FocusHandle,
    FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, anchored, black, deferred, div, point, pulsating_between, px,
};

use crate::icons::{self, Icon};
use crate::store::Store;
use crate::theme::Palette;

/// Farthest the pointer may move between the press and the release of a click: past it, it was a drag.
const CLICK_SLOP: Pixels = px(4.0);
const PULSE: Duration = Duration::from_secs(2);
/// A few pixels that slowly fade need no more, and each frame draws the view around them again.
const PULSE_FRAMES_PER_SECOND: f32 = 12.0;
const FADE: Duration = Duration::from_millis(150);

/// What the keyboard reaches with Tab and presses with Enter or Space, ringed while it has the focus.
pub trait KeyboardStop: StatefulInteractiveElement + Styled {
    fn keyboard_stop(self, palette: &Palette) -> Self {
        let ring = BoxShadow {
            color: palette.ring,
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(2.0),
            inset: false,
        };
        self.tab_index(0)
            .role(Role::Button)
            .focus_visible(move |style| style.shadow(vec![ring]))
    }
}

impl<E: StatefulInteractiveElement + Styled> KeyboardStop for E {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonLook {
    Primary,
    Outline,
    Ghost,
}

/// Whether the pointer stayed in place: a drag that starts on a button moves what is under it instead.
pub fn is_still(event: &ClickEvent) -> bool {
    match event {
        ClickEvent::Mouse(click) => {
            let moved = click.up.position - click.down.position;
            moved.x.abs() <= CLICK_SLOP && moved.y.abs() <= CLICK_SLOP
        }
        ClickEvent::Keyboard(_) | ClickEvent::Touch(_) => true,
    }
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: ButtonLook,
    is_disabled: bool,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    let hover = palette.secondary;
    let base = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(32.0))
        .px_3()
        .rounded(px(8.0))
        .border_1()
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .role(Role::Button)
        .aria_label(label.clone());
    let styled = match look {
        ButtonLook::Primary => base
            .bg(palette.primary)
            .border_color(palette.primary)
            .text_color(palette.primary_foreground),
        ButtonLook::Outline => base
            .bg(palette.background)
            .border_color(palette.border)
            .text_color(palette.foreground),
        ButtonLook::Ghost => base
            .border_color(gpui_kit::transparent_black())
            .text_color(palette.foreground),
    };
    if is_disabled {
        return styled.opacity(0.5).child(label);
    }
    styled
        .cursor_pointer()
        .keyboard_stop(palette)
        .hover(move |style| match look {
            ButtonLook::Primary => style.opacity(0.9),
            ButtonLook::Outline | ButtonLook::Ghost => style.bg(hover),
        })
        .on_click(on_click)
        .child(label)
}

/// A button that calls the daemon and says in place when the call failed. `is_single_use` keeps it
/// disabled once done: the thing it acts on is about to go away.
pub fn call_button(
    key: String,
    label: String,
    look: ButtonLook,
    is_single_use: bool,
    store: &Store,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    use crate::store::Call;
    let call = store.call(&key);
    let is_disabled = call == Some(&Call::Pending) || (is_single_use && call == Some(&Call::Done));
    let label = match call {
        Some(Call::Failed(_)) => atlas_i18n::tr!("Échec, réessayer", "Failed, retry"),
        _ => label,
    };
    button(SharedString::from(key), label, look, is_disabled, palette, on_click)
}

pub fn icon_button(
    id: impl Into<ElementId>,
    icon: Icon,
    icon_size: f32,
    side: f32,
    label: impl Into<SharedString>,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (hover, strong, label) = (palette.secondary, palette.foreground, label.into());
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(px(10.0))
        .text_color(palette.subtle)
        .cursor_pointer()
        .keyboard_stop(palette)
        .aria_label(label.clone())
        .hover(move |style| style.bg(hover).text_color(strong))
        .tooltip(tip(label))
        .on_click(on_click)
        .child(icons::icon(icon, icon_size))
}

/// Choices side by side, one of them in force; picking that one again changes nothing.
pub fn segments(
    id: impl Into<ElementId>,
    labels: impl IntoIterator<Item = String>,
    picked: Option<usize>,
    palette: &Palette,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let on_pick = Rc::new(on_pick);
    let strong = palette.foreground;
    div()
        .id(id)
        .flex()
        .flex_none()
        .rounded(px(8.0))
        .bg(palette.secondary)
        .p(px(2.0))
        .children(labels.into_iter().enumerate().map(|(index, label)| {
            let choice = div()
                .id(index)
                .flex()
                .h(px(28.0))
                .items_center()
                .rounded(px(6.0))
                .px_3()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .role(Role::RadioButton)
                .aria_label(label.clone())
                .aria_toggled((picked == Some(index)).into());
            if picked == Some(index) {
                return choice.bg(palette.background).text_color(strong).child(label);
            }
            let on_pick = Rc::clone(&on_pick);
            choice
                .text_color(palette.muted_foreground)
                .cursor_pointer()
                .keyboard_stop(palette)
                .role(Role::RadioButton)
                .hover(move |style| style.text_color(strong))
                .on_click(move |_, window, cx| on_pick(&index, window, cx))
                .child(label)
        }))
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    let text = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

pub fn dot(side: f32, color: Hsla) -> Div {
    div().flex_none().size(px(side)).rounded_full().bg(color)
}

/// The dot of something that is running: it fades in and out, unless the system asks for less motion.
pub fn pulsing_dot(side: f32, color: Hsla) -> AnyElement {
    let pulse = Animation::new(PULSE)
        .repeat_synced()
        .with_easing(pulsating_between(0.5, 1.0))
        .with_max_fps(PULSE_FRAMES_PER_SECOND);
    dot(side, color)
        .with_animation("pulse", pulse, gpui_kit::Styled::opacity)
        .into_any_element()
}

/// Fades in an element that comes over the others.
fn fading_in(id: &'static str, element: Stateful<Div>) -> impl IntoElement {
    element.with_animation(id, Animation::new(FADE), gpui_kit::Styled::opacity)
}

/// A small label on a tinted ground: a repository, a state.
pub fn tag(text: impl Into<SharedString>, palette: &Palette) -> Div {
    div()
        .flex_none()
        .rounded(px(5.0))
        .bg(palette.secondary)
        .px(px(6.0))
        .py(px(1.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .font_weight(FontWeight::NORMAL)
        .text_color(palette.subtle)
        .whitespace_nowrap()
        .child(text.into())
}

/// A term and its value, on the two ends of a line.
pub fn recap_row(term: String, value: String, palette: &Palette) -> Div {
    div()
        .flex()
        .justify_between()
        .gap_4()
        .child(div().text_color(palette.muted_foreground).child(term))
        .child(div().text_right().child(value))
}

/// A list of rows under a thin line.
pub fn ruled(palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .pt_3()
        .border_t_1()
        .border_color(palette.border)
}

pub fn soft_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: black().opacity(0.22),
        offset: point(px(0.0), px(8.0)),
        blur_radius: px(24.0),
        spread_radius: px(-8.0),
        inset: false,
    }]
}

/// A surface under the element it is a child of, over everything else, that a click outside closes.
pub fn popover<V: 'static>(
    width: f32,
    palette: &Palette,
    cx: &Context<V>,
    close: impl Fn(&mut V, &mut Context<V>) + 'static,
    content: impl IntoElement,
) -> AnyElement {
    let surface = div()
        .id("popover")
        .occlude()
        .mt(px(6.0))
        .w(px(width))
        .max_h(px(560.0))
        .overflow_y_scroll()
        .rounded(px(10.0))
        .border_1()
        .border_color(palette.border)
        .bg(palette.card)
        .text_color(palette.foreground)
        .font_weight(FontWeight::NORMAL)
        .whitespace_normal()
        .shadow(soft_shadow())
        .p_3()
        // Read here only: the board under it must not move with the popover.
        .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(cx.listener(move |view, _, _, cx| {
            close(view, cx);
            cx.notify();
        }))
        .child(content);
    div()
        .absolute()
        .left_0()
        .bottom_0()
        .size_0()
        .child(
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(12.0))
                    .child(fading_in("popover-fade", surface)),
            )
            .with_priority(1),
        )
        .into_any_element()
}

/// A dialog in the middle of the window, over a veil that closes it. `focus` holds the focus of the
/// window while it is open: Escape is heard from there, and Tab stays inside.
pub fn dialog<V: 'static>(
    width: f32,
    height: f32,
    focus: &FocusHandle,
    palette: &Palette,
    cx: &Context<V>,
    close: impl Fn(&mut V, &mut Window, &mut Context<V>) + Clone + 'static,
    content: impl IntoElement,
) -> AnyElement {
    let close_on_veil = close.clone();
    let panel = div()
        .id("dialog")
        .role(Role::Dialog)
        .occlude()
        .flex()
        .flex_col()
        .w(px(width))
        .max_w(gpui_kit::relative(0.95))
        .h(px(height))
        .max_h(gpui_kit::relative(0.85))
        .rounded(px(14.0))
        .border_1()
        .border_color(palette.border)
        .bg(palette.background)
        .shadow(soft_shadow())
        .overflow_hidden()
        .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(content);
    let veil = div()
        .id("dialog-veil")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .bg(black().opacity(0.4))
        .on_mouse_down(
            gpui_kit::MouseButton::Left,
            cx.listener(move |view, _, window, cx| {
                close_on_veil(view, window, cx);
                cx.notify();
            }),
        )
        .on_key_down(cx.listener(move |view, event: &gpui_kit::KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                close(view, window, cx);
                cx.notify();
            }
        }))
        .child(panel.focus_trap("dialog", focus));
    fading_in("dialog-fade", veil).into_any_element()
}

/// The head of a dialog: its title and the button that closes it.
pub fn dialog_head(
    title: String,
    palette: &Palette,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .py_3()
        .pl_6()
        .pr_3()
        .border_b_1()
        .border_color(palette.line)
        .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(icon_button(
            "close-dialog",
            icons::CLOSE,
            14.0,
            36.0,
            atlas_i18n::tr!("Fermer", "Close"),
            palette,
            on_close,
        ))
}
