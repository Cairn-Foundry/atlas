// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The projects and memory tabs of the settings: where Atlas works and what it remembers.

use atlas_i18n::tr;
use gpui_kit::{Context, Div, ParentElement, Styled, div, px};

use super::rows::{change_memory_hint, failed_line, hint, muted_line, note_list};
use super::{Loaded, SettingsView};
use crate::theme::{Palette, text};

impl SettingsView {
    pub(super) fn projects(&self, palette: &Palette) -> Div {
        let about = tr!(
            "Les projets déclarés, dans lesquels Atlas peut lancer des agents.",
            "The declared projects, in which Atlas can launch agents."
        );
        div()
            .flex()
            .flex_col()
            .gap_4()
            .px_6()
            .py_4()
            .child(
                div()
                    .text_size(text::LABEL)
                    .line_height(px(18.0))
                    .text_color(palette.subtle)
                    .child(about),
            )
            .child(self.picker.clone())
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
