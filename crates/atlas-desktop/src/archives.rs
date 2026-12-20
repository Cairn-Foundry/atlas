// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The workflows taken off the board, the most recently archived first, each one restorable.

use atlas_i18n::tr;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::format;
use crate::model::ArchivedWorkflowView;
use crate::store::{Call, Store};
use crate::theme::Palette;
use crate::ui::{ButtonLook, button};

enum Archives {
    Loading,
    Failed,
    Read(Vec<ArchivedWorkflowView>),
}

pub struct ArchivesView {
    store: Entity<Store>,
    archives: Archives,
    search: Entity<InputState>,
}

fn restore_key(id: &str) -> String {
    format!("restore:{id}")
}

impl ArchivesView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("Rechercher une archive...", "Search the archives..."))
        });
        cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&store, Self::drop_restored).detach();
        let mut view = Self {
            store,
            archives: Archives::Loading,
            search,
        };
        view.load(cx);
        view
    }

    fn drop_restored(&mut self, store: Entity<Store>, cx: &mut Context<Self>) {
        if let Archives::Read(archives) = &mut self.archives {
            let store = store.read(cx);
            archives.retain(|archive| store.call(&restore_key(&archive.id)) != Some(&Call::Done));
        }
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.archives = Archives::Loading;
        cx.notify();
        let answer = self
            .store
            .read(cx)
            .request(cx, |client| client.get("/api/archived-workflows"));
        cx.spawn(async move |this, cx| {
            let archives = answer.await.map_or(Archives::Failed, Archives::Read);
            let _ = this.update(cx, |this, cx| {
                this.archives = archives;
                cx.notify();
            });
        })
        .detach();
    }

    fn row(&self, archive: &ArchivedWorkflowView, is_first: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let palette = Palette::of(cx);
        let store = self.store.read(cx);
        let key = restore_key(&archive.id);
        let date = format::date_time(&archive.archived_at);
        let has_failed = matches!(store.call(&key), Some(Call::Failed(_)));
        let (id, handle, call_key) = (archive.id.clone(), self.store.clone(), key.clone());
        let muted = || {
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(palette.muted_foreground)
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_1()
            .py_2()
            .when(!is_first, |row| row.border_t_1().border_color(palette.line))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(format!("{} {}", archive.ticket_ref, archive.title)),
                            )
                            .child(muted().child(archive.repo_name.clone()))
                            .child(muted().child(tr!("Archivé le {date}", "Archived on {date}"))),
                    )
                    .child(button(
                        SharedString::from(key.clone()),
                        tr!("Restaurer", "Restore"),
                        ButtonLook::Outline,
                        store.is_pending(&key),
                        &palette,
                        move |_, _, cx| {
                            let id = id.clone();
                            handle.update(cx, |store, cx| {
                                store.act(call_key.clone(), cx, move |client| client.agent_action(&id, "restore"));
                            });
                        },
                    )),
            )
            .when(has_failed, |row| {
                row.child(div().text_size(px(11.0)).text_color(palette.blocked_text).child(tr!(
                    "Restauration impossible. L'agent est-il encore archivé ?",
                    "Could not restore. Is the agent still archived?"
                )))
            })
    }
}

impl Render for ArchivesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let notice = |text: String| {
            div()
                .text_size(px(12.0))
                .text_color(palette.muted_foreground)
                .child(text)
        };
        let content = match &self.archives {
            Archives::Loading => {
                notice(tr!("Chargement des archives...", "Loading the archives...")).into_any_element()
            }
            Archives::Failed => div()
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    notice(tr!(
                        "Les archives sont illisibles. Le daemon répond-il ?",
                        "The archives could not be read. Is the daemon answering?"
                    ))
                    .text_color(palette.blocked_text),
                )
                .child(button(
                    "retry-archives",
                    tr!("Réessayer", "Retry"),
                    ButtonLook::Outline,
                    false,
                    &palette,
                    cx.listener(|this, _, _, cx| this.load(cx)),
                ))
                .into_any_element(),
            Archives::Read(archives) if archives.is_empty() => {
                notice(tr!("Aucun workflow archivé.", "No archived workflow.")).into_any_element()
            }
            Archives::Read(archives) => {
                let needle = self.search.read(cx).value().trim().to_lowercase();
                let shown: Vec<_> = archives
                    .iter()
                    .filter(|archive| {
                        format!("{} {} {}", archive.ticket_ref, archive.title, archive.repo_name)
                            .to_lowercase()
                            .contains(&needle)
                    })
                    .enumerate()
                    .map(|(index, archive)| self.row(archive, index == 0, cx))
                    .collect();
                if shown.is_empty() {
                    notice(tr!("Aucune archive ne correspond.", "No archive matches.")).into_any_element()
                } else {
                    div()
                        .id("archives-list")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(shown)
                        .into_any_element()
                }
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_3()
            .p_4()
            .child(Input::new(&self.search))
            .child(content)
    }
}
