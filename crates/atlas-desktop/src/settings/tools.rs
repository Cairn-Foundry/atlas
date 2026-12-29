// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tools tab of the settings: what Atlas uses on this machine, and the state of each tool.

use atlas_i18n::tr;
use gpui_kit::{
    Context, Div, FontWeight, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use super::rows::{hint, muted_line};
use super::{Loaded, SettingsView};
use crate::model::{ToolId, ToolState, ToolView};
use crate::theme::{MONO_FONT, Palette, text};
use crate::ui::{ButtonVariant, button, dot, tip};

struct ToolText {
    name: String,
    purpose: String,
    ready: String,
    install: String,
    login: Option<&'static str>,
}

fn tool_text(id: ToolId) -> ToolText {
    match id {
        ToolId::Claude => ToolText {
            name: "Claude Code".to_owned(),
            purpose: tr!(
                "Lance les sessions des agents et l'orchestrateur.",
                "Runs the sessions of the agents and the orchestrator."
            ),
            ready: tr!("Détecté", "Detected"),
            install: tr!(
                "Installez Claude Code, ou indiquez son chemin dans claudeCommand de config.yml.",
                "Install Claude Code, or give its path in claudeCommand of config.yml."
            ),
            login: None,
        },
        ToolId::Caffeinate => ToolText {
            name: tr!("Maintien en éveil", "Keeping awake"),
            purpose: tr!(
                "La commande du système qui garde la machine éveillée tant que des agents travaillent.",
                "The command of the system that keeps the machine awake while agents work."
            ),
            ready: tr!("Disponible", "Available"),
            install: tr!(
                "Aucune n'est installée (systemd-inhibit, gnome-session-inhibit, kde-inhibit ou caffeinate) : la machine peut se mettre en veille pendant que les agents travaillent.",
                "None is installed (systemd-inhibit, gnome-session-inhibit, kde-inhibit or caffeinate): the machine may go to sleep while the agents work."
            ),
            login: None,
        },
        ToolId::Gh => ToolText {
            name: "GitHub CLI".to_owned(),
            purpose: tr!(
                "Lit les merge requests GitHub et répond à leurs threads.",
                "Reads the GitHub merge requests and answers their threads."
            ),
            ready: tr!("Configuré", "Set up"),
            install: tr!(
                "Installez GitHub CLI pour que les MRs GitHub soient suivies.",
                "Install GitHub CLI so that the GitHub MRs are followed."
            ),
            login: Some("gh auth login"),
        },
        ToolId::Glab => ToolText {
            name: "GitLab CLI".to_owned(),
            purpose: tr!(
                "Lit les merge requests GitLab et répond à leurs threads.",
                "Reads the GitLab merge requests and answers their threads."
            ),
            ready: tr!("Configuré", "Set up"),
            install: tr!(
                "Installez GitLab CLI pour que les MRs GitLab soient suivies.",
                "Install GitLab CLI so that the GitLab MRs are followed."
            ),
            login: Some("glab auth login"),
        },
    }
}

fn tool_row(tool: &ToolView, index: usize, palette: &Palette) -> Div {
    let text = tool_text(tool.id);
    let mark = match tool.state {
        ToolState::Ready => dot(8.0, palette.success),
        ToolState::SignedOut => dot(8.0, palette.waiting),
        ToolState::Unavailable => dot(8.0, palette.blocked),
        ToolState::Unsupported => div()
            .flex_none()
            .size(px(8.0))
            .rounded_full()
            .border_1()
            .border_color(palette.muted_foreground),
    };
    let state = match tool.state {
        ToolState::Ready => text.ready,
        ToolState::SignedOut => tr!("Non connecté", "Signed out"),
        ToolState::Unavailable => tr!("Introuvable", "Not found"),
        ToolState::Unsupported => tr!("Absent de ce système", "Not on this system"),
    };
    let advice = match (tool.state, text.login) {
        (ToolState::Ready, _) => None,
        (ToolState::SignedOut, Some(command)) => Some(tr!(
            "Lancez {command} dans un terminal.",
            "Run {command} in a terminal."
        )),
        _ => Some(text.install),
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .py_3()
        .when(index > 0, |row| row.border_t_1().border_color(palette.line))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .font_weight(FontWeight::MEDIUM)
                .child(div().text_size(text::LABEL).child(text.name))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(text::SMALL)
                        .text_color(palette.subtle)
                        .child(mark)
                        .child(state),
                ),
        )
        .child(muted_line(text.purpose, palette))
        .children(tool.detail.clone().map(|detail| {
            div()
                .id(("tool-detail", index))
                .truncate()
                .font_family(MONO_FONT)
                .text_size(text::TINY)
                .text_color(palette.muted_foreground)
                .tooltip(tip(detail.clone()))
                .child(detail)
        }))
        .children(advice.map(|advice| muted_line(advice, palette).text_color(palette.subtle)))
}

impl SettingsView {
    pub(super) fn tools(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let is_checking = self.is_checking_tools;
        let rows = self
            .tools
            .value()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, tool)| tool_row(tool, index, palette));
        let checking = tr!("Vérification...", "Checking...");
        div()
            .child(
                hint(
                    div().flex_1().min_w_0().child(tr!(
                        "Ce dont Atlas se sert sur cette machine, vérifié à l'ouverture des paramètres.",
                        "What Atlas uses on this machine, checked when the settings open."
                    )),
                    palette,
                )
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .child(button(
                    "check-tools",
                    if is_checking {
                        checking.clone()
                    } else {
                        tr!("Vérifier à nouveau", "Check again")
                    },
                    ButtonVariant::Outline,
                    is_checking,
                    cx.listener(|this, _, _, cx| this.check_tools(cx)),
                )),
            )
            .children(
                match (&self.tools, is_checking) {
                    (_, false) if self.has_tools_failed => Some(
                        muted_line(
                            tr!(
                                "La vérification n'a pas abouti. Le daemon répond-il ?",
                                "The check did not go through. Is the daemon answering?"
                            ),
                            palette,
                        )
                        .text_color(palette.blocked_text),
                    ),
                    (Loaded::Loading | Loaded::Failed, true) => Some(muted_line(checking, palette)),
                    _ => None,
                }
                .map(|line| line.px_6().py_3()),
            )
            .child(
                div()
                    .px_6()
                    .pb_4()
                    .when(is_checking, |list| list.opacity(0.6))
                    .children(rows),
            )
            .child(div().px_6().pb_4().child(self.accounts.clone()))
    }
}
