// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The card where the master picks the folders Atlas may work in, from those Claude Code already knows.

use std::future::Future;
use std::path::PathBuf;

use adret::components::choice::Switch;
use adret::components::text_input::TextInput;
use adret::icon::IconName;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    App, Context, Div, Entity, FontWeight, IntoElement, ParentElement, Render, SharedString, Styled, Task, Window, div,
};
use serde_json::json;

use crate::model::ProjectSummary;
use crate::navigation::{search_field, search_input};
use crate::store::{LanguageChanged, Store};
use crate::theme::{Palette, text};
use crate::thread_card::frame;
use crate::ui::{Pill, disc, nothing_found, pill};

const CALL: &str = "pick-project";

pub struct ProjectPicker {
    store: Entity<Store>,
    search: Entity<TextInput>,
    /// Those that are not declared, in the order they were found.
    suggested: Vec<ProjectSummary>,
    /// The declared projects, as last seen.
    declared: Option<Vec<ProjectSummary>>,
    reading: Task<()>,
}

/// Asks the master for a folder, none when he gives up.
#[cfg(not(target_os = "linux"))]
fn ask_folder(cx: &App) -> impl Future<Output = Option<PathBuf>> + use<> {
    let chosen = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: None,
    });
    async move { chosen.await.ok()?.ok()??.into_iter().next() }
}

/// The same through the portal of the desktop, without naming the window of Atlas: GNOME attaches a
/// dialog to the window it is given, and moving one then moves the other.
#[cfg(target_os = "linux")]
fn ask_folder(_: &App) -> impl Future<Output = Option<PathBuf>> + use<> {
    let title = tr!("Choisir un dossier", "Pick a folder");
    async move {
        let request = ashpd::desktop::file_chooser::OpenFileRequest::default()
            .title(title.as_str())
            .modal(false)
            .multiple(false)
            .directory(true)
            .send()
            .await
            .inspect_err(|error| log::warn!("folder dialog: {error}"))
            .ok()?;
        let answer = request.response().ok()?;
        url::Url::parse(answer.uris().first()?.as_str())
            .ok()?
            .to_file_path()
            .ok()
    }
}

impl ProjectPicker {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, _, cx| {
            this.follow_declared(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&store, |this, _, _: &LanguageChanged, cx| {
            this.search
                .update(cx, |field, cx| field.set_placeholder(Self::search_text(), cx));
        })
        .detach();
        let mut picker = Self {
            search: search_input(Self::search_text(), cx),
            store,
            suggested: Vec::new(),
            declared: None,
            reading: Task::ready(()),
        };
        picker.follow_declared(cx);
        picker
    }

    fn search_text() -> String {
        tr!("Rechercher un projet", "Search a project")
    }

    /// What the master looks for, in lower case.
    fn query(&self, cx: &App) -> String {
        self.search.read(cx).text().trim().to_lowercase()
    }

    /// Reads the suggestions once, then only moves a project from one list to the other: read again,
    /// the daemon would suggest another one in place of each that is added.
    fn follow_declared(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        if !store.factory.is_loaded || self.declared.as_ref() == Some(&store.factory.projects) {
            return;
        }
        let projects = store.factory.projects.clone();
        if let Some(before) = self.declared.replace(projects.clone()) {
            let is_in = |list: &[ProjectSummary], path: &str| list.iter().any(|project| project.path == path);
            for removed in before.into_iter().filter(|project| !is_in(&projects, &project.path)) {
                if !is_in(&self.suggested, &removed.path) {
                    self.suggested.insert(0, removed);
                }
            }
            return;
        }
        let answer = store.request(cx, |client| client.get::<Vec<ProjectSummary>>(routes::FOUND_REPOS));
        self.reading = cx.spawn(async move |this, cx| {
            // Without them the master still picks a folder by hand.
            let found = answer.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.suggested = found;
                cx.notify();
            });
        });
    }

    fn pick_folder(&self, cx: &mut Context<Self>) {
        let chosen = ask_folder(cx);
        let store = self.store.clone();
        cx.spawn(async move |_, cx| {
            if let Some(path) = chosen.await {
                let path = path.to_string_lossy().into_owned();
                cx.update(|cx| add(&store, path, cx));
            }
        })
        .detach();
    }

    fn row(&self, project: &ProjectSummary, is_on: bool, palette: &Palette) -> Div {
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
                let path = routes::path(routes::REPO, &[&name]);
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
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(project.name.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_size(text::LABEL)
                            .text_color(palette.subtle)
                            .child(project.path.clone()),
                    ),
            )
            .child(switch)
    }

    /// One of the two lists under its name; `empty` says what an empty one means.
    fn section(
        &self,
        title: String,
        projects: &[&ProjectSummary],
        is_on: bool,
        empty: String,
        palette: &Palette,
    ) -> Div {
        let label = div()
            .px_5()
            .pt_4()
            .pb_2()
            .text_size(text::LABEL)
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.muted_foreground)
            .child(title);
        let nothing = projects.is_empty().then(|| {
            div()
                .px_5()
                .py_3()
                .border_t_1()
                .border_color(palette.line)
                .text_size(text::LABEL)
                .text_color(palette.subtle)
                .child(empty)
        });
        div()
            .child(label)
            .children(projects.iter().map(|project| self.row(project, is_on, palette)))
            .children(nothing)
    }
}

fn add(store: &Entity<Store>, path: String, cx: &mut App) {
    store.update(cx, |store, cx| {
        store.act(CALL, cx, move |client| {
            client.post(routes::REPOS, Some(&json!({ "path": path })))
        });
    });
}

impl Render for ProjectPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let store = self.store.read(cx);
        let query = self.query(cx);
        let is_found = |project: &&ProjectSummary| {
            [&project.name, &project.path]
                .iter()
                .any(|text| text.to_lowercase().contains(&query))
        };
        let projects = &store.factory.projects;
        let added: Vec<_> = projects.iter().filter(is_found).collect();
        let suggested: Vec<_> = self
            .suggested
            .iter()
            .filter(|found| !projects.iter().any(|project| project.path == found.path))
            .filter(is_found)
            .collect();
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
        let is_searching = !query.is_empty();
        let lists = if is_searching && added.is_empty() && suggested.is_empty() {
            vec![nothing_found(self.search.read(cx).text().trim(), &palette)]
        } else {
            let mut lists = Vec::new();
            if !is_searching || !added.is_empty() {
                lists.push(self.section(
                    tr!("Ajoutés", "Added"),
                    &added,
                    true,
                    tr!(
                        "Aucun pour l'instant : activez une suggestion, ou choisissez un dossier.",
                        "None yet: turn on a suggestion, or pick a folder."
                    ),
                    &palette,
                ));
            }
            if !is_searching || !suggested.is_empty() {
                lists.push(self.section(
                    tr!("Suggérés, vus dans Claude Code", "Suggested, seen in Claude Code"),
                    &suggested,
                    false,
                    tr!("Aucun autre dépôt trouvé.", "No other repository found."),
                    &palette,
                ));
            }
            lists
        };
        frame(&palette)
            .max_w_full()
            .child(head)
            .child(
                div()
                    .px_3()
                    .child(search_field(&self.search, &palette).bg(palette.bubble)),
            )
            .children(failure.map(|text| {
                div()
                    .px_5()
                    .pt_3()
                    .text_size(text::LABEL)
                    .text_color(palette.blocked_text)
                    .child(text)
            }))
            .children(lists)
    }
}
