// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The projects and memory tabs of the settings: where Atlas works and what it remembers.

use atlas_i18n::tr;
use gpui_kit::{Context, Div, FontWeight, ParentElement, Styled, div, prelude::FluentBuilder, px};

use super::rows::{change_memory_hint, failed_line, hint, muted_line, note_list};
use super::{Loaded, SettingsView};
use crate::model::ProjectView;
use crate::theme::{MONO_FONT, Palette, text};

fn project_row(project: &ProjectView, is_first: bool, palette: &Palette) -> Div {
    let count = project.agent_count;
    let agents = match count {
        0 => tr!("Aucun agent", "No agent"),
        1 => "1 agent".to_owned(),
        _ => format!("{count} agents"),
    };
    let written = |text: &String| {
        div()
            .font_family(MONO_FONT)
            .text_size(text::TINY)
            .line_height(px(16.0))
            .child(text.clone())
    };
    let missing = |text: String| div().text_color(palette.subtle).child(text);
    let line = |term: String, value: Div| {
        div()
            .flex()
            .gap_3()
            .child(
                div()
                    .flex_none()
                    .w(px(110.0))
                    .text_color(palette.muted_foreground)
                    .child(term),
            )
            .child(value.flex_1().min_w_0())
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .py_3()
        .text_size(text::SMALL)
        .when(!is_first, |row| row.border_t_1().border_color(palette.line))
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap_4()
                .font_weight(FontWeight::MEDIUM)
                .child(div().min_w_0().text_size(text::LABEL).child(project.name.clone()))
                .child(div().flex_none().text_color(palette.subtle).child(agents)),
        )
        .child(line(tr!("Chemin", "Path"), written(&project.path)))
        .child(line(
            "Remote".to_owned(),
            project
                .remote_url
                .as_ref()
                .map_or_else(|| missing(tr!("Aucun remote origin", "No origin remote")), written),
        ))
        .child(line(
            tr!("Branche par défaut", "Default branch"),
            project.base_branch.as_ref().map_or_else(
                || {
                    missing(tr!(
                        "La branche extraite dans le dépôt",
                        "The branch checked out in the repository"
                    ))
                },
                written,
            ),
        ))
        .child(line(
            tr!("Mémoire", "Memory"),
            if project.notes.is_empty() {
                missing(tr!("Aucune note pour ce projet", "No note for this project"))
            } else {
                note_list(&project.notes)
            },
        ))
}

impl SettingsView {
    pub(super) fn projects(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let about = tr!(
            "Les projets déclarés, dans lesquels Atlas peut lancer des agents.",
            "The declared projects, in which Atlas can launch agents."
        );
        let failure = self.has_projects_failed.then(|| {
            failed_line(
                tr!(
                    "La liste des projets n'a pas pu être lue. Le daemon répond-il ?",
                    "The list of projects could not be read. Is the daemon answering?"
                ),
                palette,
                cx.listener(|this, _, _, cx| this.read_projects(cx)),
            )
            .px_6()
            .pt_3()
        });
        let query = self.picker.read(cx).query(cx);
        let content = match &self.projects {
            Loaded::Loading => muted_line(tr!("Chargement des projets...", "Loading the projects..."), palette).py_3(),
            Loaded::Failed => div(),
            Loaded::Read(projects) if projects.is_empty() => muted_line(
                tr!(
                    "Aucun projet déclaré. Ajoutez-en un ci-dessus.",
                    "No project declared. Add one above."
                ),
                palette,
            )
            .py_3(),
            Loaded::Read(projects) => div().children(
                projects
                    .iter()
                    .filter(|project| {
                        let texts = [&project.name, &project.path];
                        texts.iter().any(|text| text.to_lowercase().contains(&query))
                    })
                    .enumerate()
                    .map(|(index, project)| project_row(project, index == 0, palette)),
            ),
        };
        div()
            .child(hint(format!("{about} {}", change_memory_hint()), palette))
            .child(div().px_6().py_3().child(self.picker.clone()))
            .children(failure)
            .child(content.px_6())
    }

    pub(super) fn memory(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let about = tr!(
            "Ce qui est dit à tous les agents, quel que soit leur projet.",
            "What every agent is told, whatever its project."
        );
        let content = match &self.notes {
            Loaded::Loading => muted_line(tr!("Chargement de la mémoire...", "Loading the memory..."), palette),
            Loaded::Failed => failed_line(
                tr!(
                    "La mémoire globale n'a pas pu être lue. Le daemon répond-il ?",
                    "The global memory could not be read. Is the daemon answering?"
                ),
                palette,
                cx.listener(|this, _, _, cx| this.read_notes(cx)),
            ),
            Loaded::Read(notes) if notes.is_empty() => muted_line(
                tr!("Aucune note dans la mémoire globale.", "No note in the global memory."),
                palette,
            ),
            Loaded::Read(notes) => note_list(notes),
        };
        div()
            .child(hint(format!("{about} {}", change_memory_hint()), palette))
            .child(content.px_6().py_3())
    }
}
