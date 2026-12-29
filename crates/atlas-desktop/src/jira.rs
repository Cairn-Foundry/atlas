// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The connection to Jira, in the settings. The token goes to the daemon once and never comes back.

use adret::components::text_input::TextInput;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AppContext as _, Context, Div, Entity, FontWeight, IntoElement, ParentElement, Render, Styled, Window, div, px,
};
use serde_json::json;

use crate::behaviour::{card_row, card_title};
use crate::client::{ApiError, DaemonClient};
use crate::model::JiraView;
use crate::store::Store;
use crate::theme::{Palette, text};
use crate::thread_card::frame;
use crate::ui::{Pill, pill};

const ROUTE: &str = routes::JIRA;
/// Where Atlassian gives the tokens of an account.
const TOKENS_PAGE: &str = "https://id.atlassian.com/manage-profile/security/api-tokens";

pub struct JiraCard {
    store: Entity<Store>,
    connection: Option<JiraView>,
    site: Entity<TextInput>,
    email: Entity<TextInput>,
    token: Entity<TextInput>,
    is_sending: bool,
    failure: Option<String>,
}

impl JiraCard {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let site = cx.new(|cx| {
            TextInput::new(tr!("Adresse de Jira", "Address of Jira"), cx).placeholder("https://example.atlassian.net")
        });
        let email = cx.new(|cx| {
            TextInput::new(tr!("E-mail du compte", "Email of the account"), cx).placeholder("jane@example.com")
        });
        let token = cx.new(|cx| TextInput::password(tr!("Jeton d'API", "API token"), cx));
        let card = Self {
            store,
            connection: None,
            site,
            email,
            token,
            is_sending: false,
            failure: None,
        };
        card.read(cx);
        card
    }

    fn read(&self, cx: &Context<Self>) {
        let answer = self.store.read(cx).request(cx, |client| client.get(ROUTE));
        cx.spawn(async move |this, cx| {
            let Ok(connection) = answer.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.connection = connection;
                cx.notify();
            });
        })
        .detach();
    }

    fn send(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&DaemonClient) -> Result<(), ApiError> + Send + 'static,
    ) {
        if self.is_sending {
            return;
        }
        self.is_sending = true;
        self.failure = None;
        cx.notify();
        let answer = self.store.read(cx).request(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.is_sending = false;
                match answer {
                    Ok(()) => {
                        this.token.update(cx, |token, cx| token.set_text("", cx));
                        this.read(cx);
                    }
                    Err(error) => {
                        this.failure = Some(
                            error.message_or(tr!("Jira n'a pas pu être connecté.", "Jira could not be connected.")),
                        );
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let text = |field: &Entity<TextInput>| field.read(cx).text().trim().to_owned();
        let body = json!({ "site": text(&self.site), "email": text(&self.email), "token": text(&self.token) });
        self.send(cx, move |client| client.post(ROUTE, Some(&body)));
    }

    fn connected(&self, jira: &JiraView, palette: &Palette, cx: &Context<Self>) -> Div {
        let disconnect = pill(
            "disconnect-jira",
            tr!("Déconnecter", "Disconnect"),
            Pill::Quiet,
            self.is_sending,
            palette,
            cx.listener(|this, _, _, cx| this.send(cx, |client| client.delete(ROUTE))),
        );
        let problem = jira.problem.clone().map(|problem| failure_line(problem, palette));
        let account = tr!("Connecté : {}", "Connected: {}", jira.account);
        div()
            .child(card_row(
                account,
                Some(jira.site.clone()),
                Some(disconnect.into_any_element()),
                palette,
            ))
            .children(problem)
    }

    fn form(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let field = |label: String, input: &Entity<TextInput>| {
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
                .child(input.clone())
        };
        let tokens = pill(
            "jira-tokens",
            tr!("Créer un jeton", "Create a token"),
            Pill::Quiet,
            false,
            palette,
            |_, _, cx| cx.open_url(TOKENS_PAGE),
        );
        let connect = pill(
            "connect-jira",
            if self.is_sending {
                tr!("Connexion...", "Connecting...")
            } else {
                tr!("Connecter", "Connect")
            },
            Pill::Accent,
            self.is_sending,
            palette,
            cx.listener(|this, _, _, cx| this.connect(cx)),
        );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .px_5()
            .pb_4()
            .child(
                div()
                    .text_size(text::LABEL)
                    .line_height(px(18.0))
                    .text_color(palette.subtle)
                    .child(tr!(
                        "Les tickets qui vous sont assignés entrent dans vos tâches. Le jeton reste sur cette machine.",
                        "The issues assigned to you enter your tasks. The token stays on this machine."
                    )),
            )
            .child(field(tr!("Adresse", "Address"), &self.site))
            .child(field(
                tr!(
                    "E-mail, vide pour un Jira Data Center",
                    "Email, empty for a Jira Data Center"
                ),
                &self.email,
            ))
            .child(field(tr!("Jeton d'API", "API token"), &self.token))
            .child(div().flex().justify_end().gap_2().child(tokens).child(connect))
    }
}

fn failure_line(text: String, palette: &Palette) -> Div {
    div()
        .px_5()
        .pb_4()
        .text_size(text::LABEL)
        .line_height(px(18.0))
        .text_color(palette.blocked_text)
        .child(text)
}

impl Render for JiraCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let content = match &self.connection {
            Some(jira) => self.connected(jira, &palette, cx),
            None => self.form(&palette, cx),
        };
        let failure = self.failure.clone().map(|failure| failure_line(failure, &palette));
        frame(&palette)
            .max_w_full()
            .child(card_title("Jira".to_owned()))
            .child(content)
            .children(failure)
    }
}
