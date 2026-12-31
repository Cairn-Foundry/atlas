// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The small controls every view is made of, on top of Adret: buttons, dots, rows of a recap, popovers.

use std::time::Duration;

pub use adret::components::button::ButtonVariant;

use adret::components::button::Button;
use adret::components::choice::SegmentedControl;
use adret::components::text_input::TextInput;
use adret::components::tooltip::Tooltip;
use adret::icon::IconName;
use adret::metrics::{radius, size};
use adret::theme::ActiveTheme as _;
use adret::typography::TextStyles as _;
use atlas_i18n::tr;
use gpui_kit::base::ElementExt as _;
use gpui_kit::component::FocusTrapElement as _;
use gpui_kit::component::scroll::{Scrollable, ScrollableElement as _};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, BoxShadow, ClickEvent, Context, Div, ElementId, Entity, FocusHandle,
    Focusable as _, FontWeight, Hsla, InteractiveElement, IntoElement, Length, ParentElement, Pixels, Point, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, WindowControlArea, anchored, deferred, div,
    point, prelude::FluentBuilder, pulsating_between, px,
};

use crate::icons::{self, Icon};
use crate::store::Store;
use crate::text_menu;
use crate::theme::{Palette, text};

const PULSE: Duration = Duration::from_secs(2);
/// A few pixels that slowly fade need no more, and each frame draws the view around them again.
const PULSE_FRAMES_PER_SECOND: f32 = 12.0;
const FADE: Duration = Duration::from_millis(150);

/// What the keyboard reaches with Tab and presses with Enter or Space, ringed while it has the focus.
pub trait KeyboardStop: StatefulInteractiveElement + Styled {
    fn keyboard_stop(self, palette: &Palette) -> Self {
        let line = |color, spread| BoxShadow {
            color,
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(spread),
            inset: false,
        };
        // Painted in order: the gap covers the inner half of the ring.
        let ring = vec![line(palette.ring, 4.0), line(palette.background, 2.0)];
        self.tab_index(0)
            .role(Role::Button)
            .focus_visible(move |style| style.shadow(ring))
    }
}

impl<E: StatefulInteractiveElement + Styled> KeyboardStop for E {}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: ButtonVariant,
    is_disabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id, label)
        .variant(look)
        .disabled(is_disabled)
        .on_click(on_click)
}

/// A button that calls the daemon and says in place when the call failed. `is_single_use` keeps it
/// disabled once done: the thing it acts on is about to go away.
pub fn call_button(
    key: String,
    label: String,
    look: ButtonVariant,
    is_single_use: bool,
    store: &Store,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    use crate::store::Call;
    let call = store.call(&key);
    let is_disabled = call == Some(&Call::Pending) || (is_single_use && call == Some(&Call::Done));
    let label = match call {
        Some(Call::Failed(_)) => tr!("Échec, réessayer", "Failed, retry"),
        _ => label,
    };
    button(SharedString::from(key), label, look, is_disabled, on_click)
}

/// A ghost button of Adret around an icon of Atlas, named by its tooltip.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: Icon,
    label: impl Into<SharedString>,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (hover, strong, label) = (palette.card_foot, palette.foreground, label.into());
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size::CONTROL)
        .rounded(radius::CONTROL)
        .text_color(palette.subtle)
        .cursor_pointer()
        .keyboard_stop(palette)
        .aria_label(label.clone())
        .hover(move |style| style.bg(hover).text_color(strong))
        .tooltip(tip(label))
        .on_click(on_click)
        .child(icons::icon(icon, 16.0))
}

/// How much a pill stands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pill {
    /// The main action: one per card.
    Accent,
    Quiet,
    /// Something waits for the user behind it.
    Waiting,
    /// A reply that is offered.
    Outline,
    Danger,
}

/// A rounded button, the shape of every action of a thread.
pub fn pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Pill,
    is_disabled: bool,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    bare_pill(id, label.clone(), look, is_disabled, palette, on_click).child(label)
}

/// A pill named by `label`, whose content is left to the caller.
pub fn bare_pill(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Pill,
    is_disabled: bool,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (fill, hover, text) = match look {
        Pill::Accent => (palette.accent, palette.accent.opacity(0.88), gpui_kit::white()),
        Pill::Quiet => (palette.bubble, palette.bubble_hover, palette.foreground),
        Pill::Waiting => (
            palette.waiting_wash,
            palette.waiting_text.opacity(0.22),
            palette.waiting_text,
        ),
        Pill::Outline => (palette.background, palette.bubble, palette.foreground),
        Pill::Danger => (
            palette.destructive,
            palette.destructive.opacity(0.88),
            palette.background,
        ),
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .h(px(if look == Pill::Outline { 34.0 } else { 36.0 }))
        .items_center()
        .justify_center()
        .gap_2()
        .px_4()
        .rounded(px(18.0))
        .bg(fill)
        .text_size(if look == Pill::Outline { text::LABEL } else { text::BODY })
        .line_height(px(20.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text)
        .whitespace_nowrap()
        .keyboard_stop(palette)
        .aria_label(label)
        .when(look == Pill::Outline, |pill| {
            pill.border_1()
                .border_color(palette.line)
                .font_weight(FontWeight::MEDIUM)
        })
        .map(|pill| {
            if is_disabled {
                pill.opacity(0.45)
            } else {
                pill.cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(on_click)
            }
        })
}

/// A pill that calls the daemon, and says in place when the call failed.
pub fn call_pill(
    key: &str,
    label: String,
    look: Pill,
    store: &Store,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = SharedString::from(format!("{key}:{label}"));
    pill(id, label, look, store.is_pending(key), palette, on_click)
}

/// Words that act, in the colour of a link.
pub fn link(id: String, label: String, palette: &Palette) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.accent_text)
        .cursor_pointer()
        .keyboard_stop(palette)
        .hover(|style| style.underline())
        .child(label)
}

/// The frame of a bare field of a form, whose outline tells that it is typed in.
pub fn field_frame(field: &Entity<TextInput>, palette: &Palette, window: &Window, cx: &App) -> Div {
    let is_focused = field.focus_handle(cx).is_focused(window);
    div()
        .rounded(px(14.0))
        .border_1()
        .border_color(if is_focused { palette.accent } else { palette.border })
        .bg(palette.background)
        .px(px(14.0))
        .py(px(5.0))
        .child(text_menu::field(field))
}

/// An icon in the middle of a disc.
pub fn disc(name: IconName, side: f32, fill: Hsla, color: Hsla) -> Div {
    div()
        .flex()
        .flex_none()
        .size(px(side))
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(fill)
        .child(adret::icon::Icon::new(name).color(color))
}

/// A round button that holds only an icon, named by its tooltip.
pub fn round_button(
    id: impl Into<ElementId>,
    name: IconName,
    label: impl Into<SharedString>,
    side: f32,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (hover, label) = (palette.bubble_hover, label.into());
    disc(name, side, palette.bubble, palette.foreground)
        .id(id)
        .cursor_pointer()
        .keyboard_stop(palette)
        .aria_label(label.clone())
        .tooltip(tip(label))
        .hover(move |style| style.bg(hover))
        .on_click(on_click)
}

/// A round button beside what it acts on, without a ground of its own until the pointer is on it.
pub fn quiet_button(
    id: impl Into<ElementId>,
    icon: impl IntoElement,
    label: impl Into<SharedString>,
    side: f32,
    palette: &Palette,
) -> Stateful<Div> {
    let (strong, hover, label) = (palette.foreground, palette.bubble, label.into());
    div()
        .id(id)
        .flex()
        .flex_none()
        .size(px(side))
        .items_center()
        .justify_center()
        .rounded_full()
        .text_color(palette.muted_foreground)
        .cursor_pointer()
        .keyboard_stop(palette)
        .aria_label(label.clone())
        .tooltip(tip(label))
        .hover(move |style| style.bg(hover).text_color(strong))
        .child(icon)
}

/// The round button that sends what is typed next to it, out of reach while there is nothing to send.
pub fn send_button(
    id: &'static str,
    side: f32,
    can_send: bool,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = tr!("Envoyer", "Send");
    let (fill, color) = if can_send {
        (palette.accent, gpui_kit::white())
    } else {
        (palette.bubble, palette.muted_foreground.opacity(0.6))
    };
    let hover = palette.accent.opacity(0.88);
    disc(IconName::ArrowUp, side, fill, color)
        .id(id)
        .aria_label(label.clone())
        .tooltip(tip(label))
        .when(can_send, |button| {
            button
                .cursor_pointer()
                .keyboard_stop(palette)
                .hover(move |style| style.bg(hover))
                .on_click(on_click)
        })
}

/// An area without controls that moves the window when it is dragged, as a title bar does.
pub fn drag_area(area: Div, id: &'static str, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let is_pressed = window.use_keyed_state(id, cx, |_, _| false);
    let (pressed, released) = (is_pressed.clone(), is_pressed.clone());
    area.id(id)
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(gpui_kit::MouseButton::Left, move |_, _, cx| {
            pressed.update(cx, |is_pressed, _| *is_pressed = true);
        })
        .on_mouse_up(gpui_kit::MouseButton::Left, move |_, _, cx| {
            released.update(cx, |is_pressed, _| *is_pressed = false);
        })
        .on_mouse_move(move |event, window, cx| {
            let was_pressed = is_pressed.update(cx, |is_pressed, _| std::mem::take(is_pressed));
            if was_pressed && event.pressed_button == Some(gpui_kit::MouseButton::Left) {
                window.start_window_move();
            }
        })
        .on_click(|event, window, _| {
            if event.click_count() == 2 {
                if cfg!(target_os = "macos") {
                    window.titlebar_double_click();
                } else {
                    window.zoom_window();
                }
            }
        })
}

/// Choices side by side, one of them in force; picking that one again changes nothing.
pub fn segments(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    labels: impl IntoIterator<Item = String>,
    picked: Option<usize>,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> SegmentedControl {
    let labels: Vec<_> = labels.into_iter().collect();
    // Past the last choice, none is shown as picked.
    let shown = picked.unwrap_or(labels.len());
    SegmentedControl::new(id, name, labels, shown).on_change(move |index, window, cx| {
        if picked != Some(index) {
            on_pick(&index, window, cx);
        }
    })
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    Tooltip::new(text).build()
}

/// The tooltip of what needs a sentence or two on top of its name.
pub fn tip_about(
    text: impl Into<SharedString>,
    about: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    Tooltip::new(text).description(about).build()
}

/// A column that scrolls, with the bar that tells where it stands.
pub fn scrolling(id: impl Into<SharedString>, column: Div) -> Scrollable<Div> {
    column.overflow_y_scrollbar().id(id.into())
}

/// The rows of a list that fills what is left of its column: the bar runs beside them, in the margin
/// of the column.
pub fn scrolling_list(id: impl Into<SharedString>, rows: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .mr(px(-8.0))
        .child(scrolling(id, div().size_full()).child(div().pr(px(12.0)).child(rows)))
}

/// Bars as those of a signal, `lit` of them in `color`, `scale` times their size in a list.
pub fn signal_bars(lit: usize, count: u8, scale: f32, color: Hsla, palette: &Palette) -> Div {
    // Seen on any ground, that of a selected row included.
    let unlit = palette.foreground.opacity(0.18);
    let bars = (0..count).map(|index| {
        div()
            .w(px(2.5 * scale))
            .h(px((4.0 + 3.0 * f32::from(index)) * scale))
            .rounded(px(scale))
            .bg(if usize::from(index) < lit { color } else { unlit })
    });
    div().flex().flex_none().items_end().gap(px(1.5 * scale)).children(bars)
}

/// How many things wait, over the corner of the relative element it is put in. Nothing when none does.
pub fn count_badge(count: usize, palette: &Palette) -> Option<Div> {
    let text = match count {
        0 => return None,
        1..=99 => count.to_string(),
        _ => "99+".to_owned(),
    };
    Some(
        div()
            .absolute()
            .top(px(1.0))
            .right(px(1.0))
            .flex()
            .min_w(px(18.0))
            .h(px(18.0))
            .px(px(4.0))
            .items_center()
            .justify_center()
            .rounded(px(9.0))
            .bg(palette.accent)
            .text_color(gpui_kit::white())
            .text_size(px(10.0))
            .line_height(px(18.0))
            .font_weight(FontWeight::BOLD)
            .child(text),
    )
}

/// What a list shows when it has nothing to show: why, and what to do about it.
pub fn empty_list(name: IconName, title: String, hint: String, palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .px_4()
        .py_8()
        .text_center()
        .child(disc(name, 48.0, palette.floating, palette.subtle).mb_2())
        .child(
            div()
                .text_size(text::BODY)
                .line_height(px(20.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .max_w(px(260.0))
                .text_size(text::LABEL)
                .line_height(px(18.0))
                .text_color(palette.muted_foreground)
                .child(hint),
        )
}

/// The empty list of a search, which names what was looked for.
pub fn nothing_found(query: &str, palette: &Palette) -> Div {
    empty_list(
        IconName::Search,
        tr!("Aucun résultat", "No result"),
        tr!(
            "Rien ne correspond à \"{query}\". Essayez un mot plus court.",
            "Nothing matches \"{query}\". Try a shorter word."
        ),
        palette,
    )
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
fn fading_in(id: &'static str, element: impl IntoElement + Styled + 'static) -> impl IntoElement {
    element.with_animation(id, Animation::new(FADE), gpui_kit::Styled::opacity)
}

/// A small label on a tinted ground: a repository, a state.
pub fn tag(text: impl Into<SharedString>, palette: &Palette) -> Div {
    div()
        .flex_none()
        .rounded(radius::MARK)
        .bg(palette.secondary)
        .px(px(6.0))
        .py(px(1.0))
        .text_note()
        .text_color(palette.subtle)
        .whitespace_nowrap()
        .child(text.into())
}

/// What stands beside a thread or a session: cards on a ground of their own.
pub fn side_panel(palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .w(px(320.0))
        .h_full()
        .gap_3()
        .rounded(px(24.0))
        .bg(palette.bubble)
        .p_3()
        .text_size(text::BODY)
        .line_height(px(20.0))
}

/// A card of the side panel.
pub fn panel_card(palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .rounded(px(20.0))
        .bg(palette.background)
        .p_4()
}

/// One line of a card of the side panel: a mark, a name, and what it took at the other end.
pub fn panel_line(mark: impl IntoElement, name: Div, took: Option<String>, palette: &Palette) -> Div {
    div()
        .flex()
        .min_w_0()
        .items_center()
        .gap_3()
        .child(mark)
        .child(name.flex_1().min_w_0().truncate())
        .children(took.map(|took| {
            div()
                .flex_none()
                .text_size(text::SMALL)
                .text_color(palette.muted_foreground)
                .child(took)
        }))
}

/// Has a line answer the pointer: its ground reaches past the words, which stay in their column.
pub fn pressable(line: Div, id: String, palette: &Palette) -> Stateful<Div> {
    let hover = palette.bubble;
    line.id(SharedString::from(id))
        .mx(px(-8.0))
        .my(px(-4.0))
        .px_2()
        .py_1()
        .rounded(radius::CONTROL)
        .cursor_pointer()
        .keyboard_stop(palette)
        .hover(move |style| style.bg(hover))
}

/// The name of a group of rows in a list, that folds it and that it is dragged by: the grip says so
/// under the pointer. `action` is what can be done with all its rows.
pub fn group_header(
    id: String,
    mark: impl IntoElement,
    title: String,
    action: Option<AnyElement>,
    is_folded: bool,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = palette.selected.opacity(0.5);
    let caret = if is_folded {
        IconName::CaretRight
    } else {
        IconName::CaretDown
    };
    let group = SharedString::from(id);
    div()
        .id(group.clone())
        .group(group.clone())
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .rounded(radius::CONTROL)
        .text_size(text::LABEL)
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.subtle)
        .cursor_pointer()
        .keyboard_stop(palette)
        .aria_label(title.clone())
        .aria_expanded(!is_folded)
        .hover(move |style| style.bg(hover))
        .on_click(on_click)
        .child(mark)
        .child(div().flex_1().min_w_0().truncate().child(title))
        .children(action)
        .child(
            div()
                .flex_none()
                .opacity(0.0)
                .group_hover(group, |style| style.opacity(1.0))
                .child(adret::icon::Icon::new(IconName::Grip).color(palette.muted_foreground)),
        )
        .child(adret::icon::Icon::new(caret).color(palette.muted_foreground))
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
        .border_color(palette.line)
}

/// The surface of a menu, that a click outside or Escape closes. `focus` holds the focus of the
/// window while it is open.
fn menu_surface<V: 'static, E: IntoElement>(
    focus: &FocusHandle,
    palette: &Palette,
    cx: &Context<V>,
    close: impl Fn(&mut V, &mut Context<V>) + Clone + 'static,
    rows: impl IntoIterator<Item = E>,
) -> AnyElement {
    let close_on_escape = close.clone();
    let surface = div()
        .id("menu")
        .role(Role::Menu)
        .occlude()
        .flex()
        .flex_col()
        .mt(px(6.0))
        .min_w(px(244.0))
        .rounded(px(18.0))
        .bg(palette.background)
        .border_1()
        .border_color(palette.line)
        .shadow(vec![cx.theme().shadow_float()])
        .p(px(6.0))
        .on_mouse_down_out(cx.listener(move |view, _, _, cx| {
            close(view, cx);
            cx.notify();
        }))
        .on_key_down(cx.listener(move |view, event: &gpui_kit::KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                close_on_escape(view, cx);
                cx.notify();
            }
        }))
        .children(rows)
        // Pressed, it would clear the text it is about to copy.
        .keep_text_selection("menu-selection")
        .focus_trap("menu", focus);
    fading_in("menu-fade", surface).into_any_element()
}

/// A menu under the button it comes from.
pub fn menu<V: 'static, E: IntoElement>(
    focus: &FocusHandle,
    palette: &Palette,
    cx: &Context<V>,
    close: impl Fn(&mut V, &mut Context<V>) + Clone + 'static,
    rows: impl IntoIterator<Item = E>,
) -> AnyElement {
    let surface = menu_surface(focus, palette, cx, close, rows);
    div()
        .absolute()
        .left_0()
        .bottom_0()
        .size_0()
        .child(deferred(anchored().snap_to_window_with_margin(px(20.0)).child(surface)).with_priority(1))
        .into_any_element()
}

/// The menu of a right click, where the pointer was.
pub fn context_menu<V: 'static, E: IntoElement>(
    at: Point<Pixels>,
    focus: &FocusHandle,
    palette: &Palette,
    cx: &Context<V>,
    close: impl Fn(&mut V, &mut Context<V>) + Clone + 'static,
    rows: impl IntoIterator<Item = E>,
) -> AnyElement {
    let surface = menu_surface(focus, palette, cx, close, rows);
    deferred(
        anchored()
            .position(at)
            .snap_to_window_with_margin(px(8.0))
            .child(surface),
    )
    // Over a dialog and an enlarged card, which hold texts too.
    .with_priority(3)
    .into_any_element()
}

/// The place of a text that is on its way. It fades in and out, unless the system asks for less motion.
pub fn skeleton(width: impl Into<Length> + Clone, height: f32, palette: &Palette) -> AnyElement {
    let pulse = Animation::new(PULSE)
        .repeat_synced()
        .with_easing(pulsating_between(0.45, 1.0))
        .with_max_fps(PULSE_FRAMES_PER_SECOND);
    div()
        .flex_none()
        .w(width)
        .h(px(height))
        .rounded(px((height / 2.0).min(10.0)))
        // Over any ground, the one of a selected row included.
        .bg(palette.foreground.opacity(0.12))
        .with_animation("skeleton", pulse, gpui_kit::Styled::opacity)
        .into_any_element()
}

pub fn menu_row(
    id: impl Into<ElementId>,
    name: IconName,
    label: String,
    color: Hsla,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = palette.bubble;
    div()
        .id(id)
        .flex()
        .min_h(px(40.0))
        .items_center()
        .gap(px(10.0))
        .px_3()
        .rounded(px(12.0))
        .text_size(text::BODY)
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .whitespace_nowrap()
        .cursor_pointer()
        .keyboard_stop(palette)
        .role(Role::MenuItem)
        .aria_label(label.clone())
        .hover(move |style| style.bg(hover))
        .on_click(on_click)
        .child(adret::icon::Icon::new(name))
        .child(label)
}
