// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Who a merge request is given to and its labels, picked under its title and set on its forge.

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, Context, Div, Focusable as _, FontWeight, Hsla, InteractiveElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};

use super::{DeliveriesView, call_key, delivery_ref};
use crate::model::{AwaitingState, DeliveryView, MergeOptions, TriageField, TriageView};
use crate::navigation::search_field;
use crate::store::triage_key;
use crate::theme::{Palette, text};
use crate::ui::{KeyboardStop as _, dot, menu, skeleton, tip};

const FIELDS: [TriageField; 4] = [
    TriageField::Assignees,
    TriageField::Reviewers,
    TriageField::Target,
    TriageField::Labels,
];
/// Past it, what can be picked in a menu scrolls.
pub(super) const CHOICES_HEIGHT: f32 = 280.0;

/// What can be picked for a field.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    /// What the forge knows it by.
    name: String,
    /// The full name of a person.
    about: Option<String>,
    color: Option<u32>,
}

fn field_label(field: TriageField) -> String {
    match field {
        TriageField::Assignees => tr!("Assigné à", "Assigned to"),
        TriageField::Reviewers => tr!("Relu par", "Reviewed by"),
        TriageField::Labels => tr!("Labels", "Labels"),
        TriageField::Target => tr!("Vers", "Into"),
    }
}

fn chosen(triage: &TriageView, field: TriageField) -> &[String] {
    match field {
        TriageField::Assignees => &triage.assignees,
        TriageField::Reviewers => &triage.reviewers,
        TriageField::Labels => &triage.chosen_labels,
        TriageField::Target => std::slice::from_ref(&triage.target),
    }
}

/// The choices of a field that hold these words, those already chosen first. One that is chosen but that
/// the forge no longer offers stays there, to be taken off.
fn choices(triage: &TriageView, field: TriageField, query: &str) -> Vec<Choice> {
    let picked = chosen(triage, field);
    let mut offered: Vec<_> = match field {
        TriageField::Labels => {
            let labels = triage.labels.iter();
            labels
                .map(|label| Choice {
                    name: label.name.clone(),
                    about: None,
                    color: u32::from_str_radix(&label.color, 16).ok(),
                })
                .collect()
        }
        TriageField::Target => {
            let branches = triage.branches.iter();
            branches
                .map(|branch| Choice {
                    name: branch.clone(),
                    about: None,
                    color: None,
                })
                .collect()
        }
        TriageField::Assignees | TriageField::Reviewers => {
            let people = triage.people.iter();
            people
                // A forge refuses that someone reviews his own merge request.
                .filter(|person| field != TriageField::Reviewers || person.login != triage.author)
                .map(|person| Choice {
                    name: person.login.clone(),
                    about: person.name.clone(),
                    color: None,
                })
                .collect()
        }
    };
    for name in picked {
        if offered.iter().all(|choice| choice.name != *name) {
            offered.push(Choice {
                name: name.clone(),
                about: None,
                color: None,
            });
        }
    }
    let holds = |text: &str| text.to_lowercase().contains(query);
    offered.retain(|choice| holds(&choice.name) || choice.about.as_deref().is_some_and(holds));
    offered.sort_by_key(|choice| (!is_oneself(triage, field, &choice.name), !picked.contains(&choice.name)));
    offered
}

/// Whether picking this name is the user taking the merge request on.
fn is_oneself(triage: &TriageView, field: TriageField, name: &str) -> bool {
    field == TriageField::Assignees
        && triage.viewer.as_deref() == Some(name)
        && triage.assignees.iter().all(|assignee| assignee != name)
}

/// The names once this one was clicked: taken off when it was there, else added. A merge request goes
/// into one branch, and only one.
fn toggled(field: TriageField, names: &[String], name: &str) -> Vec<String> {
    if field == TriageField::Target {
        return vec![name.to_owned()];
    }
    let mut left: Vec<_> = names.iter().filter(|known| *known != name).cloned().collect();
    if left.len() == names.len() {
        left.push(name.to_owned());
    }
    left
}

fn color_dot(color: Option<u32>, palette: &Palette) -> Div {
    dot(10.0, color.map_or(palette.subtle, |color| Hsla::from(rgb(color))))
}

/// The button of a field: its name, then what is chosen for it.
fn selector_button(label: String, values: Vec<Div>, is_open: bool, palette: &Palette) -> Stateful<Div> {
    let hover = palette.bubble;
    div()
        .id(SharedString::from(format!("triage:{label}")))
        .flex()
        .flex_wrap()
        .min_h(px(30.0))
        .items_center()
        .gap_2()
        .px_3()
        .rounded(px(15.0))
        .text_size(text::LABEL)
        .cursor_pointer()
        .keyboard_stop(palette)
        .aria_label(label.clone())
        .aria_expanded(is_open)
        .hover(move |style| style.bg(hover))
        .child(div().text_color(palette.muted_foreground).child(label))
        .children(values)
        .child(Icon::new(IconName::CaretDown).color(palette.subtle))
}

impl DeliveriesView {
    fn choice_row(
        &self,
        delivery: &DeliveryView,
        triage: &TriageView,
        field: TriageField,
        choice: Choice,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let picked = chosen(triage, field);
        let is_picked = picked.contains(&choice.name);
        let is_pending = self.store.read(cx).is_pending(&triage_key(&delivery.url));
        let names = toggled(field, picked, &choice.name);
        let (label, about) = if is_oneself(triage, field, &choice.name) {
            (tr!("Me l'assigner", "Assign to me"), Some(choice.name.clone()))
        } else {
            (choice.name.clone(), choice.about)
        };
        let (delivery, hover) = (delivery.clone(), palette.bubble);
        div()
            .id(SharedString::from(format!("choice:{}", choice.name)))
            .flex()
            .flex_none()
            .h(px(36.0))
            .items_center()
            .gap_2()
            .px_3()
            .rounded(px(12.0))
            .text_size(text::BODY)
            .aria_label(label.clone())
            .aria_selected(is_picked)
            .keyboard_stop(palette)
            .map(|row| {
                if is_pending {
                    row.opacity(0.6)
                } else {
                    row.cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if field == TriageField::Target {
                                this.triage_field = None;
                                if is_picked {
                                    cx.notify();
                                    return;
                                }
                            }
                            this.store
                                .update(cx, |store, cx| store.set_triage(&delivery, field, &names, cx));
                        }))
                }
            })
            .when(field == TriageField::Labels, |row| {
                row.child(color_dot(choice.color, palette))
            })
            .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text::LABEL)
                    .text_color(palette.subtle)
                    .children(about),
            )
            .when(is_picked, |row| {
                row.child(Icon::new(IconName::Check).color(palette.accent_text))
            })
    }

    fn triage_menu(
        &self,
        delivery: &DeliveryView,
        triage: &TriageView,
        field: TriageField,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let query = self.triage_search.read(cx).text().trim().to_lowercase();
        let found = choices(triage, field, &query);
        let nothing = found.is_empty().then(|| {
            div()
                .px_3()
                .py_2()
                .text_size(text::LABEL)
                .text_color(palette.subtle)
                .child(tr!("Rien à choisir ici", "Nothing to pick here"))
        });
        let rows = found
            .into_iter()
            .map(|choice| self.choice_row(delivery, triage, field, choice, palette, cx));
        let content = div()
            .flex()
            .flex_col()
            .w(px(300.0))
            .gap_1()
            .child(search_field(&self.triage_search, palette).bg(palette.bubble))
            .child(
                div()
                    .id("triage-choices")
                    .flex()
                    .flex_col()
                    .max_h(px(CHOICES_HEIGHT))
                    .overflow_y_scroll()
                    .children(rows)
                    .children(nothing),
            );
        let close = |this: &mut Self, _: &mut Context<Self>| this.triage_field = None;
        menu(&self.focus, palette, cx, close, [content])
    }

    fn open_triage(&mut self, field: TriageField, window: &mut Window, cx: &mut Context<Self>) {
        self.triage_field = (self.triage_field != Some(field)).then_some(field);
        if self.triage_field.is_some() {
            self.triage_search.update(cx, |search, cx| search.set_text("", cx));
            self.triage_search.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    fn selector(
        &self,
        delivery: &DeliveryView,
        triage: &TriageView,
        field: TriageField,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let picked = chosen(triage, field);
        let values = if picked.is_empty() {
            let nobody = if field == TriageField::Labels {
                tr!("Aucun", "None")
            } else {
                tr!("Personne", "Nobody")
            };
            vec![div().text_color(palette.subtle).child(nobody)]
        } else {
            let names = picked.iter().map(|name| {
                let label = triage.labels.iter().find(|label| label.name == *name);
                let color = label.and_then(|label| u32::from_str_radix(&label.color, 16).ok());
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(field == TriageField::Labels, |value| {
                        value.child(color_dot(color, palette))
                    })
                    .child(name.clone())
            });
            names.collect()
        };
        let is_open = self.triage_field == Some(field);
        let button = selector_button(field_label(field), values, is_open, palette)
            .on_click(cx.listener(move |this, _, window, cx| this.open_triage(field, window, cx)));
        div()
            .relative()
            .child(button)
            .children(is_open.then(|| self.triage_menu(delivery, triage, field, palette, cx)))
    }

    /// What the merge does besides: the settings decide until the user picks for this one.
    fn options_selector(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Div {
        let options = delivery.merge_options;
        let deletes = (
            "option:delete-branch",
            tr!("Supprimer la branche", "Delete the branch"),
            options.deletes_branch,
            MergeOptions {
                deletes_branch: !options.deletes_branch,
                ..options
            },
        );
        let squashes = (
            "option:squash",
            tr!("Squasher les commits", "Squash the commits"),
            options.squashes,
            MergeOptions {
                squashes: !options.squashes,
                ..options
            },
        );
        let all = [deletes, squashes];
        let picked = all.iter().filter(|(_, _, is_on, _)| *is_on);
        let mut values: Vec<_> = picked
            .map(|(_, label, ..)| div().font_weight(FontWeight::SEMIBOLD).child(label.clone()))
            .collect();
        if values.is_empty() {
            values.push(div().text_color(palette.subtle).child(tr!("Aucune", "None")));
        }
        let button = selector_button("Options".to_owned(), values, self.is_options_menu_open, palette).on_click(
            cx.listener(|this, _, window, cx| {
                this.is_options_menu_open = !this.is_options_menu_open;
                if this.is_options_menu_open {
                    this.focus.focus(window, cx);
                }
                cx.notify();
            }),
        );
        let popover = self.is_options_menu_open.then(|| {
            let is_pending = self.store.read(cx).is_pending(&triage_key(&delivery.url));
            let rows = all.map(|(id, label, is_on, wanted)| {
                let delivery = delivery.clone();
                let hover = palette.bubble;
                div()
                    .id(id)
                    .flex()
                    .flex_none()
                    .h(px(36.0))
                    .items_center()
                    .gap_2()
                    .px_3()
                    .rounded(px(12.0))
                    .text_size(text::BODY)
                    .aria_label(label.clone())
                    .aria_selected(is_on)
                    .keyboard_stop(palette)
                    .map(|row| {
                        if is_pending {
                            return row.opacity(0.6);
                        }
                        row.cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| this.set_options(&delivery, wanted, cx)))
                    })
                    .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(label))
                    .when(is_on, |row| {
                        row.child(Icon::new(IconName::Check).color(palette.accent_text))
                    })
            });
            let close = |this: &mut Self, _: &mut Context<Self>| this.is_options_menu_open = false;
            menu(&self.focus, palette, cx, close, rows)
        });
        div().relative().child(button).children(popover)
    }

    fn set_options(&self, delivery: &DeliveryView, options: MergeOptions, cx: &mut Context<Self>) {
        let mut body = delivery_ref(delivery);
        body["options"] = serde_json::json!(options);
        self.store.update(cx, |store, cx| {
            store.act(triage_key(&delivery.url), cx, move |client| {
                client.post(routes::DELIVERY_OPTIONS, Some(&body))
            });
        });
    }

    /// Leaves the merge request to the colleague who was just picked, and tells once they answered.
    fn awaiting_button(
        &self,
        delivery: &DeliveryView,
        triage: &TriageView,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let is_offered = delivery.awaiting.is_some() || !triage.reviewers.is_empty();
        if delivery.assigned.is_some() || !is_offered {
            return None;
        }
        let (icon, label, about, ink) = match delivery.awaiting {
            None => (
                IconName::Clock,
                tr!("Attendre un retour", "Wait for an answer"),
                tr!(
                    "La MR se met de côté et revient dès qu'un collègue y fait quelque chose",
                    "The MR steps aside and comes back once a colleague does something on it"
                ),
                palette.muted_foreground,
            ),
            Some(AwaitingState::Waiting) => (
                IconName::Clock,
                tr!("En attente d'un retour", "Waiting for an answer"),
                tr!("Ne plus attendre", "Stop waiting"),
                palette.waiting_text,
            ),
            Some(AwaitingState::Answered) => (
                IconName::Chat,
                tr!("Retour reçu", "Answer received"),
                tr!("Marquer comme vu", "Mark as seen"),
                palette.accent_text,
            ),
        };
        let is_pending = self.store.read(cx).is_pending(&call_key(delivery));
        let (picked, is_awaiting, hover) = (delivery.clone(), delivery.awaiting.is_none(), palette.bubble);
        let button = div()
            .id("await-colleague")
            .flex()
            .h(px(30.0))
            .items_center()
            .gap_2()
            .px_3()
            .rounded(px(15.0))
            .text_size(text::LABEL)
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink)
            .aria_label(label.clone())
            .keyboard_stop(palette)
            .tooltip(tip(about))
            .child(Icon::new(icon).color(ink))
            .child(label);
        Some(if is_pending {
            button.opacity(0.6)
        } else {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| this.await_colleague(&picked, is_awaiting, cx)))
        })
    }

    /// The people and the labels of the merge request on the sheet, each a click away from another choice.
    pub(super) fn triage_bar(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let read = store.triage.as_ref().filter(|read| read.url == delivery.url);
        let bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px(px(60.0))
            .pb(px(10.0));
        let said = |reason: String| {
            div()
                .px_3()
                .text_size(text::LABEL)
                .text_color(palette.blocked_text)
                .child(reason)
        };
        match read.and_then(|read| read.triage.as_ref()) {
            None => bar.child(
                div()
                    .flex()
                    .h(px(30.0))
                    .items_center()
                    .gap_4()
                    .px_3()
                    .children([110.0, 130.0, 90.0].map(|width| skeleton(px(width), 12.0, palette))),
            ),
            Some(Err(reason)) => bar.child(said(reason.clone())),
            Some(Ok(triage)) => {
                let fallback = tr!(
                    "La forge n'a pas pris le changement.",
                    "The forge did not take the change."
                );
                let failure = store.failure(&triage_key(&delivery.url), fallback);
                let (before, labels) = FIELDS.split_at(FIELDS.len() - 1);
                let selector = |field: &TriageField| self.selector(delivery, triage, *field, palette, cx);
                bar.children(before.iter().map(selector))
                    .child(self.options_selector(delivery, palette, cx))
                    .children(labels.iter().map(selector))
                    .children(self.awaiting_button(delivery, triage, palette, cx))
                    .children(failure.map(said))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn triage() -> TriageView {
        serde_json::from_value(json!({ "author": "jane",
            "people": [{ "login": "jane", "name": "Jane Doe" }, { "login": "sam", "name": "Sam Roe" }],
            "labels": [{ "name": "bug", "color": "d73a4a" }, { "name": "export", "color": "0e8a16" }],
            "assignees": ["gone"], "reviewers": [], "chosenLabels": ["export"],
            "branches": ["develop", "main"], "target": "main" }))
        .expect("a triage")
    }

    #[test]
    fn offers_what_the_forge_would_take_and_what_is_already_there() {
        let names = |field, query: &str| -> Vec<String> {
            choices(&triage(), field, query)
                .into_iter()
                .map(|choice| choice.name)
                .collect()
        };
        assert_eq!(names(TriageField::Assignees, ""), ["gone", "jane", "sam"]);
        assert_eq!(names(TriageField::Reviewers, ""), ["sam"]);
        assert_eq!(names(TriageField::Labels, ""), ["export", "bug"]);
        assert_eq!(names(TriageField::Assignees, "roe"), ["sam"]);
        assert_eq!(names(TriageField::Target, ""), ["main", "develop"]);
    }

    #[test]
    fn offers_the_user_to_take_it_first_until_it_is_his() {
        let mut triage = TriageView {
            viewer: Some("sam".to_owned()),
            ..triage()
        };
        let names = |triage: &TriageView, field| -> Vec<String> {
            let found = choices(triage, field, "").into_iter();
            found.map(|choice| choice.name).collect()
        };
        assert_eq!(names(&triage, TriageField::Assignees), ["sam", "gone", "jane"]);
        assert!(is_oneself(&triage, TriageField::Assignees, "sam"));
        assert!(!is_oneself(&triage, TriageField::Reviewers, "sam"));
        triage.assignees = vec!["sam".to_owned()];
        assert!(!is_oneself(&triage, TriageField::Assignees, "sam"));
    }

    #[test]
    fn a_click_on_what_is_chosen_takes_it_off() {
        let names = ["a".to_owned(), "b".to_owned()];
        assert_eq!(toggled(TriageField::Labels, &names, "a"), ["b"]);
        assert_eq!(toggled(TriageField::Labels, &names, "c"), ["a", "b", "c"]);
    }

    #[test]
    fn a_merge_request_always_goes_into_one_branch() {
        let target = ["main".to_owned()];
        assert_eq!(toggled(TriageField::Target, &target, "develop"), ["develop"]);
        assert_eq!(toggled(TriageField::Target, &target, "main"), ["main"]);
    }
}
