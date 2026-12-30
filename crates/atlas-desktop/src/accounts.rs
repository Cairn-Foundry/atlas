// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The accounts connected with a token, in the settings: the forges and the Jira sites, one for each
//! address.
//! A token goes to the daemon once and never comes back.

use adret::components::text_input::TextInput;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, FontWeight, IntoElement, ParentElement, Render, SharedString,
    Styled, Window, div, px,
};
use serde_json::json;

use crate::behaviour::{card_row, card_title};
use crate::client::{ApiError, DaemonClient};
use crate::model::{Forge, ForgeAccountView, JiraView};
use crate::store::Store;
use crate::theme::{Palette, text};
use crate::thread_card::frame;
use crate::ui::{Pill, field_frame, pill};

/// Where Atlassian gives the tokens of an account.
const JIRA_TOKENS: &str = "https://id.atlassian.com/manage-profile/security/api-tokens";

/// The two cards, which fail and wait each on its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Card {
    Forges,
    Jira,
}

pub struct AccountCards {
    store: Entity<Store>,
    forges: Vec<ForgeAccountView>,
    jira: Vec<JiraView>,
    /// The card whose form is open next to the accounts already connected.
    adding: Option<Card>,
    forge_address: Entity<TextInput>,
    forge_token: Entity<TextInput>,
    jira_site: Entity<TextInput>,
    jira_email: Entity<TextInput>,
    jira_token: Entity<TextInput>,
    sending: Option<Card>,
    failure: Option<(Card, String)>,
}

/// The page of a forge that makes a token with what Atlas needs, by the address typed so far.
fn tokens_page(address: &str) -> Option<String> {
    let address = address.trim();
    let host = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = host.split('/').next().filter(|host| host.contains('.'))?;
    Some(if host.contains("github") || host.ends_with(".ghe.com") {
        format!("https://{host}/settings/tokens/new?description=Atlas&scopes=repo,project,read:org")
    } else {
        format!("https://{host}/-/user_settings/personal_access_tokens?name=Atlas&scopes=api")
    })
}

fn field(label: String, input: Div) -> Div {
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
        .child(input)
}

fn small_text(text: String) -> Div {
    div().text_size(text::LABEL).line_height(px(18.0)).child(text)
}

fn failure_line(text: String, palette: &Palette) -> Div {
    small_text(text).px_5().pb_4().text_color(palette.blocked_text)
}

impl AccountCards {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let mut input = |label: String, placeholder: &'static str| {
            cx.new(|cx| TextInput::new(label, cx).placeholder(placeholder).bare())
        };
        let forge_address = input(tr!("Adresse de la forge", "Address of the forge"), "https://gitlab.com");
        let jira_site = input(
            tr!("Adresse de Jira", "Address of Jira"),
            "https://example.atlassian.net",
        );
        let jira_email = input(tr!("E-mail du compte", "Email of the account"), "jane@example.com");
        let mut token = || cx.new(|cx| TextInput::password(tr!("Jeton d'API", "API token"), cx).bare());
        let (forge_token, jira_token) = (token(), token());
        let cards = Self {
            store,
            forges: Vec::new(),
            jira: Vec::new(),
            adding: None,
            forge_address,
            forge_token,
            jira_site,
            jira_email,
            jira_token,
            sending: None,
            failure: None,
        };
        cards.read(cx);
        // The page that makes a token follows the address as it is typed.
        cx.observe(&cards.forge_address, |_, _, cx| cx.notify()).detach();
        cards
    }

    fn read(&self, cx: &Context<Self>) {
        let answer = self.store.read(cx).request(cx, |client| {
            Ok((client.get(routes::FORGES)?, client.get(routes::JIRA)?))
        });
        cx.spawn(async move |this, cx| {
            let Ok((forges, jira)) = answer.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.forges = forges;
                this.jira = jira;
                cx.notify();
            });
        })
        .detach();
    }

    fn send(
        &mut self,
        card: Card,
        cx: &mut Context<Self>,
        call: impl FnOnce(&DaemonClient) -> Result<(), ApiError> + Send + 'static,
    ) {
        if self.sending.is_some() {
            return;
        }
        self.sending = Some(card);
        self.failure = None;
        cx.notify();
        let answer = self.store.read(cx).request(cx, call);
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.sending = None;
                match answer {
                    Ok(()) => {
                        this.adding = None;
                        this.clear(card, cx);
                        this.read(cx);
                    }
                    Err(error) => {
                        let failure = tr!("Cela n'a pas abouti.", "This did not go through.");
                        this.failure = Some((card, error.message_or(failure)));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Empties a form, for the next account.
    fn clear(&self, card: Card, cx: &mut Context<Self>) {
        let fields = match card {
            Card::Forges => vec![&self.forge_address, &self.forge_token],
            Card::Jira => vec![&self.jira_site, &self.jira_email, &self.jira_token],
        };
        for field in fields {
            field.update(cx, |field, cx| field.set_text("", cx));
        }
    }

    fn text(input: &Entity<TextInput>, cx: &Context<Self>) -> String {
        input.read(cx).text().trim().to_owned()
    }

    fn connect(&mut self, card: Card, cx: &mut Context<Self>) {
        let (route, body) = match card {
            Card::Forges => (
                routes::FORGES,
                json!({ "address": Self::text(&self.forge_address, cx), "token": Self::text(&self.forge_token, cx) }),
            ),
            Card::Jira => (
                routes::JIRA,
                json!({ "site": Self::text(&self.jira_site, cx), "email": Self::text(&self.jira_email, cx),
                    "token": Self::text(&self.jira_token, cx) }),
            ),
        };
        self.send(card, cx, move |client| client.post(route, Some(&body)));
    }

    /// An account in service, with what goes wrong with it.
    fn connected(
        &self,
        (name, account, problem): (String, &str, Option<&String>),
        (card, route): (Card, String),
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let disconnect = pill(
            SharedString::from(format!("disconnect:{route}")),
            tr!("Déconnecter", "Disconnect"),
            Pill::Quiet,
            self.sending.is_some(),
            palette,
            cx.listener(move |this, _, _, cx| {
                let route = route.clone();
                this.send(card, cx, move |client| client.delete(&route));
            }),
        );
        let detail = tr!("Connecté : {account}", "Connected: {account}");
        div()
            .child(card_row(
                name,
                Some(detail),
                Some(disconnect.into_any_element()),
                palette,
            ))
            .children(problem.map(|problem| failure_line(problem.clone(), palette)))
    }

    fn form(
        &self,
        card: Card,
        purpose: String,
        fields: Vec<Div>,
        tokens: Option<String>,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let (tokens_id, connect_id) = match card {
            Card::Forges => ("forge-tokens", "connect-forge"),
            Card::Jira => ("jira-tokens", "connect-jira"),
        };
        let has_page = tokens.is_some();
        let create = pill(
            tokens_id,
            tr!("Créer un jeton", "Create a token"),
            Pill::Quiet,
            !has_page,
            palette,
            move |_, _, cx| {
                if let Some(page) = &tokens {
                    cx.open_url(page);
                }
            },
        );
        let connect = pill(
            connect_id,
            if self.sending == Some(card) {
                tr!("Connexion...", "Connecting...")
            } else {
                tr!("Connecter", "Connect")
            },
            Pill::Accent,
            self.sending.is_some(),
            palette,
            cx.listener(move |this, _, _, cx| this.connect(card, cx)),
        );
        let cancel = (self.adding == Some(card)).then(|| {
            pill(
                SharedString::from(format!("cancel-{connect_id}")),
                tr!("Annuler", "Cancel"),
                Pill::Quiet,
                self.sending.is_some(),
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.adding = None;
                    this.failure = None;
                    this.clear(card, cx);
                    cx.notify();
                }),
            )
        });
        let buttons = div().flex().justify_end().gap_2().children(cancel);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .px_5()
            .pb_4()
            .child(small_text(purpose).text_color(palette.subtle))
            .children(fields)
            .child(buttons.child(create).child(connect))
    }

    /// The button that opens the form of one more account.
    fn add(&self, card: Card, label: String, palette: &Palette, cx: &Context<Self>) -> Div {
        let id = match card {
            Card::Forges => "add-forge",
            Card::Jira => "add-jira",
        };
        let add = pill(
            id,
            label,
            Pill::Quiet,
            self.sending.is_some(),
            palette,
            cx.listener(move |this, _, _, cx| {
                this.adding = Some(card);
                cx.notify();
            }),
        );
        div().flex().justify_end().px_5().pb_4().child(add)
    }

    fn forges(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let typed = |field| field_frame(field, palette, window, cx);
        let mut content: Vec<AnyElement> = Vec::new();
        for forge in &self.forges {
            let kind = match forge.forge {
                Forge::Github => "GitHub",
                Forge::Gitlab => "GitLab",
            };
            let shown = (
                format!("{kind}, {}", forge.host),
                forge.account.as_str(),
                forge.problem.as_ref(),
            );
            let route = routes::path(routes::FORGE, &[&forge.host]);
            content.push(
                self.connected(shown, (Card::Forges, route), palette, cx)
                    .into_any_element(),
            );
        }
        if !self.forges.is_empty() && self.adding != Some(Card::Forges) {
            let label = tr!("Ajouter une instance", "Add an instance");
            content.push(self.add(Card::Forges, label, palette, cx).into_any_element());
            return content;
        }
        let purpose = tr!(
            "Autant d'instances que vous voulez, un compte par adresse : gitlab.com et celle de votre entreprise vivent côte à côte, chaque projet prend celui de son dépôt. Sans jeton, Atlas passe par gh et glab. Les agents reçoivent le jeton de leur projet, il reste sur cette machine.",
            "As many instances as you want, one account for each address: gitlab.com and the one of your company live side by side, each project takes the one of its repository. Without a token, Atlas goes through gh and glab. The agents get the token of their project, it stays on this machine."
        );
        let fields = vec![
            field(tr!("Adresse", "Address"), typed(&self.forge_address)),
            field(tr!("Jeton d'accès", "Access token"), typed(&self.forge_token)),
        ];
        let tokens = tokens_page(&Self::text(&self.forge_address, cx));
        let form = self.form(Card::Forges, purpose, fields, tokens, palette, cx);
        content.push(form.into_any_element());
        content
    }

    fn jira(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> Vec<Div> {
        let typed = |field| field_frame(field, palette, window, cx);
        let connected = self.jira.iter().map(|jira| {
            let shown = (jira.site.clone(), jira.account.as_str(), jira.problem.as_ref());
            let route = routes::path(routes::JIRA_SITE, &[&jira.site]);
            self.connected(shown, (Card::Jira, route), palette, cx)
        });
        let mut content: Vec<Div> = connected.collect();
        if !self.jira.is_empty() && self.adding != Some(Card::Jira) {
            let label = tr!("Ajouter un Jira", "Add a Jira");
            content.push(self.add(Card::Jira, label, palette, cx));
            return content;
        }
        let purpose = tr!(
            "Autant de Jira que vous voulez, un compte par adresse. Les tickets qui vous sont assignés entrent dans vos tâches. Le jeton reste sur cette machine.",
            "As many Jira sites as you want, one account for each address. The issues assigned to you enter your tasks. The token stays on this machine."
        );
        let fields = vec![
            field(tr!("Adresse", "Address"), typed(&self.jira_site)),
            field(
                tr!(
                    "E-mail, vide pour un Jira Data Center",
                    "Email, empty for a Jira Data Center"
                ),
                typed(&self.jira_email),
            ),
            field(tr!("Jeton d'API", "API token"), typed(&self.jira_token)),
        ];
        content.push(self.form(Card::Jira, purpose, fields, Some(JIRA_TOKENS.to_owned()), palette, cx));
        content
    }

    fn failure_of(&self, card: Card, palette: &Palette) -> Option<Div> {
        let (failed, failure) = self.failure.as_ref()?;
        (*failed == card).then(|| failure_line(failure.clone(), palette))
    }
}

impl Render for AccountCards {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                frame(&palette)
                    .max_w_full()
                    .child(card_title("GitHub, GitLab".to_owned()))
                    .children(self.forges(&palette, window, cx))
                    .children(self.failure_of(Card::Forges, &palette)),
            )
            .child(
                frame(&palette)
                    .max_w_full()
                    .child(card_title("Jira".to_owned()))
                    .children(self.jira(&palette, window, cx))
                    .children(self.failure_of(Card::Jira, &palette)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leads_to_the_tokens_of_the_forge_that_is_typed() {
        for (address, page) in [
            ("github.com", Some("https://github.com/settings/tokens/new")),
            (
                "https://git.example.com/team/shop",
                Some("https://git.example.com/-/user_settings/personal_access_tokens"),
            ),
            ("https://git", None),
            ("", None),
        ] {
            let found = tokens_page(address);
            let found = found.as_deref().and_then(|found| found.split('?').next());
            assert_eq!(found, page, "{address}");
        }
    }
}
