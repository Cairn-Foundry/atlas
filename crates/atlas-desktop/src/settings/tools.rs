// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tools tab of the settings: what Atlas uses on this machine, and the state of each tool.

use atlas_i18n::tr;
use gpui_kit::{
    Context, Div, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use super::SettingsView;
use crate::behaviour::{card_row, card_title};
use crate::model::{ToolId, ToolState, ToolView};
use crate::theme::{Palette, text};
use crate::thread_card::frame;
use crate::ui::{Pill, dot, pill, tip};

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
    let about = match advice {
        Some(advice) => format!("{} {advice}", text.purpose),
        None => text.purpose,
    };
    let state = div()
        .id(("tool-state", index))
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .text_size(text::LABEL)
        .text_color(palette.subtle)
        .when_some(tool.detail.clone(), |state, detail| state.tooltip(tip(detail)))
        .child(mark)
        .child(state);
    card_row(text.name, Some(about), Some(state.into_any_element()), palette)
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
        let check = pill(
            "check-tools",
            if is_checking {
                tr!("Vérification...", "Checking...")
            } else {
                tr!("Vérifier à nouveau", "Check again")
            },
            Pill::Quiet,
            is_checking,
            palette,
            cx.listener(|this, _, _, cx| this.check_tools(cx)),
        );
        let failure = (self.has_tools_failed && !is_checking).then(|| {
            div()
                .px_5()
                .pb_4()
                .text_size(text::LABEL)
                .text_color(palette.blocked_text)
                .child(tr!(
                    "La vérification n'a pas abouti. Le daemon répond-il ?",
                    "The check did not go through. Is the daemon answering?"
                ))
        });
        let machine = frame(palette)
            .max_w_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt_1()
                    .pr_4()
                    .child(card_title(tr!("Sur cette machine", "On this machine")))
                    .child(check),
            )
            .children(failure)
            .child(div().when(is_checking, |list| list.opacity(0.6)).children(rows));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .px_6()
            .py_4()
            .child(machine)
            .child(self.accounts.clone())
    }
}
