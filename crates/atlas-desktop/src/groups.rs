// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sections that fold, in the order the master gives them by dragging one over another.

use gpui_kit::{
    AppContext as _, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::preferences::Preferences;
use crate::theme::{Palette, text};

/// The sections that are put in order together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sections {
    Tasks,
    Deliveries,
    Session,
}

impl Sections {
    /// The name their order is stored under.
    fn key(self) -> &'static str {
        match self {
            Self::Tasks => "tasks",
            Self::Deliveries => "deliveries",
            Self::Session => "session",
        }
    }
}

/// A section on its way to another place, drawn under the pointer.
#[derive(Clone)]
struct Dragged {
    key: String,
    title: String,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        div()
            .px_3()
            .py_1()
            .rounded(px(12.0))
            .border_1()
            .border_color(palette.line)
            .bg(palette.background)
            .text_size(text::LABEL)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.foreground)
            .child(self.title.clone())
    }
}

/// The usual sections in the order that was stored; one the store knows nothing of keeps its place
/// after the one it usually follows.
fn ordered(stored: &[String], usual: &[String]) -> Vec<String> {
    let mut order: Vec<String> = stored.iter().filter(|key| usual.contains(key)).cloned().collect();
    for (index, key) in usual.iter().enumerate() {
        if order.contains(key) {
            continue;
        }
        let before = index.checked_sub(1).map(|index| &usual[index]);
        let place = before.and_then(|before| order.iter().position(|placed| placed == before));
        order.insert(place.map_or(0, |place| place + 1), key.clone());
    }
    order
}

/// `key` takes the place of `target`, which moves out of its way.
fn moved(mut order: Vec<String>, key: &str, target: &str) -> Vec<String> {
    let place = |wanted: &str| order.iter().position(|placed| placed == wanted);
    if let (Some(from), Some(to)) = (place(key), place(target)) {
        let key = order.remove(from);
        order.insert(to, key);
    }
    order
}

/// The keys of the sections, in the order the master gave them.
pub fn order(sections: Sections, usual: &[String], preferences: &Preferences) -> Vec<String> {
    let stored = preferences.section_order.get(sections.key());
    ordered(stored.map_or(&[], Vec::as_slice), usual)
}

/// Lets the master drag a section by its header, and drop another one on it.
pub fn movable<V: 'static>(
    header: Stateful<Div>,
    sections: Sections,
    key: &str,
    title: &str,
    usual: Vec<String>,
    palette: &Palette,
    cx: &Context<V>,
) -> Stateful<Div> {
    let dragged = Dragged {
        key: key.to_owned(),
        title: title.to_owned(),
    };
    let (target, ground) = (key.to_owned(), palette.selected);
    header
        .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
        .drag_over::<Dragged>(move |style, _, _, _| style.bg(ground))
        .on_drop(cx.listener(move |_, dragged: &Dragged, _, cx| {
            let order = moved(order(sections, &usual, Preferences::of(cx)), &dragged.key, &target);
            Preferences::change(cx, |preferences| {
                preferences.section_order.insert(sections.key().to_owned(), order);
            });
            cx.notify();
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(names: &str) -> Vec<String> {
        names.chars().map(String::from).collect()
    }

    #[test]
    fn a_section_takes_the_place_it_is_dropped_on() {
        assert_eq!(moved(keys("abcd"), "a", "c"), keys("bcad"));
        assert_eq!(moved(keys("abcd"), "d", "b"), keys("adbc"));
        assert_eq!(moved(keys("abcd"), "b", "b"), keys("abcd"));
        // Dragged from another list.
        assert_eq!(moved(keys("abcd"), "z", "b"), keys("abcd"));
    }

    #[test]
    fn a_section_added_or_gone_since_leaves_the_others_in_order() {
        assert_eq!(ordered(&[], &keys("abc")), keys("abc"));
        assert_eq!(ordered(&keys("cxa"), &keys("abc")), keys("cab"));
        assert_eq!(ordered(&keys("cb"), &keys("abc")), keys("acb"));
    }
}
