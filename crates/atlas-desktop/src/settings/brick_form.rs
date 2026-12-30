// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The form where the master describes a brick of his own.

use adret::components::choice::Switch;
use adret::components::text_input::{InputEvent, TextInput};
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AppContext as _, Context, Div, Entity, EventEmitter, FontWeight, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use serde_json::json;

use super::rows::muted_line;
use crate::behaviour::{MODEL_LABELS, MODELS, card_row, card_title};
use crate::store::Store;
use crate::theme::{Palette, text};
use crate::thread_card::frame;
use crate::ui::{Pill, field_frame, pill, segments};

const CALL: &str = "create-brick";

/// The form is over, the brick added or not.
pub struct Closed;

pub struct BrickForm {
    store: Entity<Store>,
    name: Entity<TextInput>,
    description: Entity<TextInput>,
    instructions: Entity<TextInput>,
    result: Entity<TextInput>,
    model: usize,
    needs_approval: bool,
}

impl EventEmitter<Closed> for BrickForm {}

fn field(label: String, about: String, input: Div, palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(text::LABEL)
                .font_weight(FontWeight::MEDIUM)
                .child(label),
        )
        .child(muted_line(about, palette))
        .child(div().pt_1().child(input))
}

impl BrickForm {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let name = cx.new(|cx| {
            TextInput::new(tr!("Nom", "Name"), cx)
                .placeholder(tr!("Vérifier l'accessibilité", "Check the accessibility"))
                .bare()
        });
        let description = cx.new(|cx| {
            TextInput::area(tr!("Quand l'utiliser", "When to use it"), 2, cx)
                .placeholder(tr!(
                    "Après l'implémentation, quand un écran a changé",
                    "After the implementation, when a screen changed"
                ))
                .bare()
        });
        let instructions = cx.new(|cx| {
            TextInput::area(tr!("Ce que l'agent doit faire", "What the agent must do"), 5, cx)
                .placeholder(tr!(
                    "Ouvre chaque écran modifié et vérifie le contraste et le clavier",
                    "Open each changed screen and check the contrast and the keyboard"
                ))
                .bare()
        });
        let result = cx.new(|cx| {
            TextInput::new(tr!("Ce qu'il doit rendre", "What it must hand back"), cx)
                .placeholder(tr!(
                    "La liste des problèmes, avec l'écran",
                    "The list of the problems, with the screen"
                ))
                .bare()
        });
        for field in [&name, &description, &instructions, &result] {
            // What is missing decides whether the brick can be created.
            cx.subscribe(field, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        }
        Self {
            store,
            name,
            description,
            instructions,
            result,
            model: 1,
            needs_approval: false,
        }
    }

    fn create(&self, cx: &mut Context<Self>) {
        let read = |field: &Entity<TextInput>| field.read(cx).text().trim().to_owned();
        let body = json!({
            "name": read(&self.name),
            "description": read(&self.description),
            "instructions": read(&self.instructions),
            "result": read(&self.result),
            "model": MODELS[self.model],
            "needsApproval": self.needs_approval,
        });
        let form = cx.weak_entity();
        self.store.update(cx, |store, cx| {
            let call = move |client: &crate::client::DaemonClient| client.post(routes::BRICKS, Some(&body));
            store.act_then(CALL, cx, call, move |(), cx| {
                let _ = form.update(cx, |_, cx| cx.emit(Closed));
            });
        });
    }
}

impl Render for BrickForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let [name, description, instructions, result] =
            [&self.name, &self.description, &self.instructions, &self.result]
                .map(|field| field_frame(field, &palette, window, cx));
        let store = self.store.read(cx);
        let is_sending = store.is_pending(CALL);
        let failure = store.failure(CALL, tr!("La brique n'a pas été créée.", "The brick was not created."));
        let is_complete = [&self.name, &self.description, &self.instructions, &self.result]
            .iter()
            .all(|field| !field.read(cx).text().trim().is_empty());
        let models = segments(
            "brick-model",
            tr!("Modèle", "Model"),
            MODEL_LABELS.map(str::to_owned),
            Some(self.model),
            cx.listener(|this, picked: &usize, _, cx| {
                this.model = *picked;
                cx.notify();
            }),
        );
        let form = cx.entity();
        let approval_label = tr!("Attendre votre validation", "Wait for your approval");
        let approval = Switch::new("brick-approval", approval_label.clone(), self.needs_approval)
            .without_label()
            .on_change(move |is_on, _, cx| {
                form.update(cx, |this, cx| {
                    this.needs_approval = is_on;
                    cx.notify();
                });
            });
        let cancel = pill(
            "cancel-brick",
            tr!("Annuler", "Cancel"),
            Pill::Quiet,
            is_sending,
            &palette,
            cx.listener(|_, _, _, cx| cx.emit(Closed)),
        );
        let create = pill(
            "create-brick",
            tr!("Créer la brique", "Create the brick"),
            Pill::Accent,
            is_sending || !is_complete,
            &palette,
            cx.listener(|this, _, _, cx| this.create(cx)),
        );
        let fields = div()
            .flex()
            .flex_col()
            .gap_4()
            .px_5()
            .pb_4()
            .child(field(
                tr!("Nom", "Name"),
                tr!(
                    "Ce que vous lirez dans les parcours.",
                    "What you read in the workflows."
                ),
                name,
                &palette,
            ))
            .child(field(
                tr!("Quand l'utiliser", "When to use it"),
                tr!(
                    "Atlas s'appuie dessus pour la placer dans un parcours.",
                    "Atlas relies on it to put the brick in a workflow."
                ),
                description,
                &palette,
            ))
            .child(field(
                tr!("Ce que l'agent doit faire", "What the agent must do"),
                tr!(
                    "Ses consignes, avec ce qui dit qu'il a fini.",
                    "Its instructions, with what tells it is done."
                ),
                instructions,
                &palette,
            ))
            .child(field(
                tr!("Ce qu'il doit rendre", "What it must hand back"),
                tr!("Transmis aux briques suivantes.", "Handed to the next bricks."),
                result,
                &palette,
            ));
        frame(&palette)
            .max_w_full()
            .child(card_title(tr!("Nouvelle brique", "New brick")))
            .child(fields)
            .child(card_row(
                tr!("Modèle", "Model"),
                None,
                Some(models.into_any_element()),
                &palette,
            ))
            .child(card_row(
                approval_label,
                Some(tr!(
                    "L'agent s'arrête à la fin de la brique jusqu'à votre accord",
                    "The agent stops at the end of the brick until you agree"
                )),
                Some(approval.into_any_element()),
                &palette,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .px_5()
                    .py_3()
                    .border_t_1()
                    .border_color(palette.line)
                    .children(
                        failure.map(|failure| muted_line(failure, &palette).flex_1().text_color(palette.blocked_text)),
                    )
                    .child(cancel)
                    .child(create),
            )
    }
}
