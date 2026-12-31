// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The habits: where the master writes what Atlas must do by itself, and what Atlas understood of
//! it. The settings and the welcome show the same.

use adret::components::choice::Switch;
use adret::components::text_input::TextInput;
use adret::icon::IconName;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use serde_json::json;

use crate::behaviour::card_title;
use crate::format::message_time;
use crate::model::{HabitState, HabitView};
use crate::store::Store;
use crate::theme::{MONO_FONT, Palette, text};
use crate::thread_card::frame;
use crate::ui::{Pill, field_frame, link, pill, round_button};

/// Under which the store remembers the last change of a habit.
const CALL: &str = "habits";

pub struct HabitsView {
    store: Entity<Store>,
    field: Entity<TextInput>,
    /// The habit whose words are in the field, none when it writes a new one.
    edited_id: Option<String>,
    /// The habit whose script is shown.
    unfolded_id: Option<String>,
}

/// Words to start from, under a short name: the master changes them before he adds them.
fn examples() -> [(String, String); 3] {
    [
        (
            tr!("Point sur mes tickets", "Update on my tickets"),
            tr!(
                "Chaque matin à 9 h, dis-moi où en sont mes tickets et par quoi commencer.",
                "Every morning at 9, tell me where my tickets stand and what to start with."
            ),
        ),
        (
            tr!("CI cassée", "Broken CI"),
            tr!(
                "Quand une pipeline échoue, cherche la cause et dis-moi ce que tu proposes.",
                "When a pipeline fails, look for the cause and tell me what you suggest."
            ),
        ),
        (
            tr!("Dépendances", "Dependencies"),
            tr!(
                "Le premier de chaque mois, dis-moi quelles dépendances sont à mettre à jour.",
                "On the first of each month, tell me which dependencies need an update."
            ),
        ),
    ]
}

/// What Atlas understood of a habit, under its words.
fn understood(habit: &HabitView, palette: &Palette) -> Div {
    let line = div()
        .flex()
        .flex_wrap()
        .gap_x_2()
        .text_size(text::LABEL)
        .line_height(px(18.0))
        .text_color(palette.subtle);
    match habit.state {
        HabitState::Reading => line.child(tr!("Je lis ce que vous voulez...", "Reading what you want...")),
        HabitState::Unclear => line
            .text_color(palette.waiting_text)
            .children(habit.problem.clone().map(|problem| div().min_w_0().child(problem))),
        HabitState::On | HabitState::Off => {
            let exception = habit
                .exception
                .as_ref()
                .map(|exception| tr!("Sauf : {exception}", "Except: {exception}"));
            let scope = habit
                .project
                .clone()
                .unwrap_or_else(|| tr!("tous les projets", "all projects"));
            line.children(habit.when.clone().map(|when| {
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.accent_text)
                    .child(when)
            }))
            .child(scope)
            .children(habit.action.clone().map(|action| div().w_full().child(action)))
            .children(exception.map(|exception| div().w_full().child(exception)))
        }
    }
}

impl HabitsView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let field = cx.new(|cx| {
            TextInput::area(
                tr!("Ce que vous voulez, et dans quel cas", "What you want, and when"),
                2,
                cx,
            )
            .placeholder(tr!(
                "Quand un ticket reste sans réponse deux jours, prépare-moi un message",
                "When a ticket gets no answer for two days, prepare a message for me"
            ))
            .bare()
        });
        Self {
            store,
            field,
            edited_id: None,
            unfolded_id: None,
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let path = match self.edited_id.take() {
            Some(id) => routes::path(routes::HABIT, &[&id]),
            None => routes::HABITS.to_owned(),
        };
        self.store.update(cx, |store, cx| {
            store.act(CALL, cx, move |client| {
                client.post(&path, Some(&json!({ "text": text })))
            });
        });
        self.field.update(cx, |field, cx| field.set_text("", cx));
        cx.notify();
    }

    fn write(&mut self, text: &str, edited_id: Option<String>, cx: &mut Context<Self>) {
        self.edited_id = edited_id;
        self.field.update(cx, |field, cx| field.set_text(text, cx));
        cx.notify();
    }

    fn form(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        let examples = examples().into_iter().enumerate().map(|(index, (name, words))| {
            pill(
                ("habit-example", index),
                name,
                Pill::Outline,
                false,
                palette,
                cx.listener(move |this, _, _, cx| this.write(&words, None, cx)),
            )
        });
        let is_editing = self.edited_id.is_some();
        let label = if is_editing {
            tr!("Enregistrer", "Save")
        } else {
            tr!("Ajouter", "Add")
        };
        let cancel = is_editing.then(|| {
            pill(
                "cancel-habit",
                tr!("Annuler", "Cancel"),
                Pill::Quiet,
                false,
                palette,
                cx.listener(|this, _, _, cx| this.write("", None, cx)),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Ce que vous voulez, et dans quel cas", "What you want, and when")),
            )
            .child(field_frame(&self.field, palette, window, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .when(!is_editing, |row| row.children(examples)),
                    )
                    .child(div().flex().flex_none().gap_2().children(cancel).child(pill(
                        "save-habit",
                        label,
                        Pill::Accent,
                        false,
                        palette,
                        cx.listener(|this, _, _, cx| this.save(cx)),
                    ))),
            )
    }

    /// The script that checks a habit, on demand, and when it last did.
    fn check(&self, habit: &HabitView, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let script = habit.script.clone()?;
        let is_unfolded = self.unfolded_id.as_ref() == Some(&habit.id);
        let label = if is_unfolded {
            tr!("Masquer le script", "Hide the script")
        } else {
            tr!("Vérifié par un script", "Checked by a script")
        };
        let id = habit.id.clone();
        let toggle = link(format!("habit-script:{id}"), label, palette).on_click(cx.listener(move |this, _, _, cx| {
            this.unfolded_id = (this.unfolded_id.as_ref() != Some(&id)).then(|| id.clone());
            cx.notify();
        }));
        let now = self.store.read(cx).now;
        let last = habit.last_run_at.as_ref().map(|at| {
            let at = message_time(at, now);
            div()
                .text_color(palette.subtle)
                .child(tr!("dernier passage : {at}", "last run: {at}"))
        });
        let source = is_unfolded.then(|| {
            div()
                .id(SharedString::from(format!("habit-source:{}", habit.id)))
                .max_h(px(320.0))
                .overflow_scroll()
                .rounded(px(14.0))
                .bg(palette.bubble)
                .p_3()
                .font_family(MONO_FONT)
                .whitespace_nowrap()
                .children(script.lines().map(|line| {
                    let line = if line.is_empty() { " " } else { line };
                    div().child(line.to_owned())
                }))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .text_size(text::LABEL)
                .line_height(px(18.0))
                .child(div().flex().flex_wrap().gap_x_2().child(toggle).children(last))
                .children(source),
        )
    }

    fn row(&self, habit: &HabitView, palette: &Palette, cx: &Context<Self>) -> Div {
        let id = &habit.id;
        let key = |name: &str| SharedString::from(format!("{name}:{id}"));
        let path = routes::path(routes::HABIT, &[id]);
        let is_known = matches!(habit.state, HabitState::On | HabitState::Off);
        let switch = is_known.then(|| -> AnyElement {
            let (store, path) = (self.store.clone(), path.clone());
            let label = tr!("Suivre cette habitude", "Follow this habit");
            Switch::new(key("habit-switch"), label, habit.state == HabitState::On)
                .without_label()
                .on_change(move |is_on, _, cx| {
                    let path = path.clone();
                    store.update(cx, |store, cx| {
                        store.act(CALL, cx, move |client| {
                            client.post(&path, Some(&json!({ "isOn": is_on })))
                        });
                    });
                })
                .into_any_element()
        });
        let (words, edited_id) = (habit.text.clone(), id.clone());
        let edit = round_button(
            key("edit-habit"),
            IconName::Edit,
            tr!("Changer les mots", "Change the words"),
            32.0,
            palette,
            cx.listener(move |this, _, _, cx| this.write(&words, Some(edited_id.clone()), cx)),
        );
        let store = self.store.clone();
        let remove = round_button(
            key("remove-habit"),
            IconName::Trash,
            tr!("Retirer cette habitude", "Remove this habit"),
            32.0,
            palette,
            move |_, _, cx| {
                let path = path.clone();
                store.update(cx, |store, cx| {
                    store.act(CALL, cx, move |client| client.delete(&path));
                });
            },
        );
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px_5()
            .py_3()
            .border_t_1()
            .border_color(palette.line)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(habit.text.clone()))
                    .child(understood(habit, palette))
                    .children(self.check(habit, palette, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(edit)
                    .child(remove)
                    .children(switch),
            )
    }
}

impl Render for HabitsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let store = self.store.read(cx);
        let fallback = tr!("L'habitude n'a pas été enregistrée.", "The habit was not saved.");
        let failure = store.failure(CALL, fallback);
        let habits = store.factory.habits.clone();
        let list = (!habits.is_empty()).then(|| {
            frame(&palette)
                .max_w_full()
                .child(card_title(tr!("Vos habitudes", "Your habits")))
                .children(habits.iter().map(|habit| self.row(habit, &palette, cx)))
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap_5()
            .child(self.form(&palette, window, cx))
            .children(failure.map(|failure| {
                div().text_size(text::LABEL)
                    .text_color(palette.blocked_text)
                    .child(failure)
            }))
            .children(list)
            .child(
                div()
                    .px_5().text_size(text::LABEL)
                    .line_height(px(18.0))
                    .text_color(palette.subtle)
                    .child(tr!(
                        "Une habitude ne donne aucune permission de plus. Un point manqué est rattrapé en un seul message.",
                        "A habit gives no extra permission. Missed moments are caught up in a single message."
                    )),
            )
    }
}
