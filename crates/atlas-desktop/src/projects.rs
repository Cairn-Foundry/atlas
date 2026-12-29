// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The card where the master picks the folders Atlas may work in, from those Claude Code already knows.

use adret::components::choice::Switch;
use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::{
    Context, Entity, FontWeight, IntoElement, ParentElement, PathPromptOptions, Render, SharedString, Styled, Task,
    Window, div, px,
};
use serde_json::json;

use crate::client::path_segment;
use crate::model::ProjectSummary;
use crate::store::Store;
use crate::theme::Palette;
use crate::thread_card::frame;
use crate::ui::{Pill, disc, pill};

const CALL: &str = "pick-project";

pub struct ProjectPicker {
    store: Entity<Store>,
    found: Vec<ProjectSummary>,
    /// The declared projects when `found` was read: another list, and it is read again.
    declared: Option<Vec<ProjectSummary>>,
    reading: Task<()>,
}

impl ProjectPicker {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, _, cx| {
            this.read_found(cx);
            cx.notify();
        })
        .detach();
        let mut picker = Self {
            store,
            found: Vec::new(),
            declared: None,
            reading: Task::ready(()),
        };
        picker.read_found(cx);
        picker
    }

    fn read_found(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if !store.factory.is_loaded || self.declared.as_ref() == Some(&store.factory.projects) {
            return;
        }
        self.declared = Some(store.factory.projects.clone());
        let answer = store.request(cx, |client| client.get::<Vec<ProjectSummary>>("/api/found-repos"));
        self.reading = cx.spawn(async move |this, cx| {
            // Without them the master still picks a folder by hand.
            let found = answer.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.found = found;
                cx.notify();
            });
        });
    }

    fn pick_folder(&self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        let store = self.store.clone();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            if let Some(path) = paths.first() {
                let path = path.to_string_lossy().into_owned();
                cx.update(|cx| add(&store, path, cx));
            }
        })
        .detach();
    }
}

fn add(store: &Entity<Store>, path: String, cx: &mut gpui_kit::App) {
    store.update(cx, |store, cx| {
        store.act(CALL, cx, move |client| {
            client.post("/api/repos", Some(&json!({ "path": path })))
        });
    });
}

impl Render for ProjectPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let store = self.store.read(cx);
        let declared = store.factory.projects.iter().map(|project| (project.clone(), true));
        let found = self
            .found
            .iter()
            .filter(|found| !store.factory.projects.iter().any(|project| project.path == found.path))
            .map(|project| (project.clone(), false));
        let rows: Vec<_> = declared
            .chain(found)
            .map(|(project, is_on)| {
                let (handle, name, path) = (self.store.clone(), project.name.clone(), project.path.clone());
                let switch = Switch::new(
                    SharedString::from(format!("project:{path}")),
                    project.name.clone(),
                    is_on,
                )
                .without_label()
                .on_change(move |is_on, _, cx| {
                    if is_on {
                        add(&handle, path.clone(), cx);
                    } else {
                        let path = format!("/api/repos/{}", path_segment(&name));
                        handle.update(cx, |store, cx| {
                            store.act(CALL, cx, move |client| client.delete(&path));
                        });
                    }
                });
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_5()
                    .py_3()
                    .border_t_1()
                    .border_color(palette.line)
                    .child(disc(IconName::Folder, 32.0, palette.bubble, palette.foreground))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(project.name))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.0))
                                    .text_color(palette.subtle)
                                    .child(project.path),
                            ),
                    )
                    .child(switch)
            })
            .collect();
        let empty = rows.is_empty().then(|| {
            div()
                .px_5()
                .py_3()
                .border_t_1()
                .border_color(palette.line)
                .text_size(px(13.0))
                .text_color(palette.subtle)
                .child(tr!(
                    "Aucun dépôt trouvé. Choisissez un dossier, ou écrivez-moi son chemin.",
                    "No repository found. Pick a folder, or write me its path."
                ))
        });
        let failure = store.failure(
            CALL,
            tr!("Le projet n'a pas pu être changé.", "The project could not be changed."),
        );
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .pl_5()
            .pr_3()
            .py_2()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Projets", "Projects")),
            )
            .child(pill(
                "pick-folder",
                tr!("Autre dossier", "Another folder"),
                Pill::Quiet,
                false,
                &palette,
                cx.listener(|this, _, _, cx| this.pick_folder(cx)),
            ));
        frame(&palette)
            .child(head)
            .children(rows)
            .children(empty)
            .children(failure.map(|text| {
                div()
                    .px_5()
                    .pb_3()
                    .text_size(px(13.0))
                    .text_color(palette.blocked_text)
                    .child(text)
            }))
    }
}
