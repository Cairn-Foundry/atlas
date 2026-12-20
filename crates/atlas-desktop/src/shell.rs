// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the window holds: the startup screen, then the header, the board or a session, and the orchestrator.

use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, StatefulInteractiveElement, StyleRefinement, Styled, Window, div, prelude::FluentBuilder,
    px,
};

use crate::archives::ArchivesView;
use crate::board::count_with;
use crate::board_view::BoardView;
use crate::icons::{self, icon, logo};
use crate::model::AgentStatus;
use crate::orchestrator::OrchestratorPanel;
use crate::session_view::SessionView;
use crate::settings::SettingsView;
use crate::store::{Gate, Store};
use crate::theme::Palette;
use crate::ui::{ButtonLook, KeyboardStop as _, button, dialog, dialog_head, dot, icon_button, pulsing_dot, tip};
use crate::updater::Updater;

const HEADER_HEIGHT: f32 = 56.0;
const STARTUP_LOGO_HEIGHT: f32 = 14.0;

enum OpenDialog {
    Archives(Entity<ArchivesView>),
    Settings(Entity<SettingsView>),
}

pub struct Shell {
    store: Entity<Store>,
    updater: Entity<Updater>,
    board: Entity<BoardView>,
    session: Option<Entity<SessionView>>,
    orchestrator: Entity<OrchestratorPanel>,
    dialog: Option<OpenDialog>,
    dialog_focus: FocusHandle,
    /// What had the focus before the dialog, and gets it back.
    focus_before: Option<FocusHandle>,
}

impl Shell {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&store, window, |shell, _, window, cx| {
            shell.follow_session(window, cx);
            cx.notify();
        })
        .detach();
        let updater = cx.new(Updater::new);
        cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        let shell = cx.weak_entity();
        let board = cx.new(|cx| {
            let on_archives = move |window: &mut Window, cx: &mut gpui_kit::App| {
                let _ = shell.update(cx, |shell, cx| shell.open_archives(window, cx));
            };
            BoardView::new(store.clone(), on_archives, cx)
        });
        Self {
            orchestrator: cx.new(|cx| OrchestratorPanel::new(store.clone(), window, cx)),
            store,
            updater,
            board,
            session: None,
            dialog: None,
            dialog_focus: cx.focus_handle(),
            focus_before: None,
        }
    }

    /// One view per session: opening another agent starts afresh, with a terminal of its own.
    fn follow_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opened = self.store.read(cx).opened_agent().map(|agent| agent.id.clone());
        let shown = self.session.as_ref().map(|session| session.read(cx).agent_id());
        if opened.as_deref() != shown {
            let store = self.store.clone();
            self.session = opened.map(|agent_id| cx.new(|cx| SessionView::new(store, agent_id, window, cx)));
        }
    }

    fn open_archives(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let archives = cx.new(|cx| ArchivesView::new(store, window, cx));
        self.show_dialog(OpenDialog::Archives(archives), window, cx);
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (store, updater) = (self.store.clone(), self.updater.clone());
        let settings = cx.new(|cx| SettingsView::new(store, updater, cx));
        self.show_dialog(OpenDialog::Settings(settings), window, cx);
    }

    fn show_dialog(&mut self, dialog: OpenDialog, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_none() {
            self.focus_before = window.focused(cx);
        }
        self.dialog = Some(dialog);
        self.dialog_focus.focus(window, cx);
        cx.notify();
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        if let Some(focus) = self.focus_before.take() {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn gate(&self, reason: Option<&str>, palette: &Palette) -> Div {
        let store = self.store.clone();
        let screen = div()
            .flex()
            .flex_col()
            .items_center()
            .max_w(px(448.0))
            .gap_3()
            .text_center()
            .child(div().py(px(21.0)).child(logo(STARTUP_LOGO_HEIGHT, palette.working)))
            .child(
                div()
                    .text_size(px(18.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Atlas"),
            );
        let screen = match reason {
            None => screen.child(
                div()
                    .text_size(px(14.0))
                    .text_color(palette.muted_foreground)
                    .child(tr!("Démarrage de l'usine...", "Starting the factory...")),
            ),
            Some(reason) => screen
                .child(
                    div()
                        .text_size(px(14.0))
                        .text_color(palette.destructive)
                        .child(reason.to_owned()),
                )
                .child(button(
                    "retry",
                    tr!("Réessayer", "Retry"),
                    ButtonLook::Primary,
                    false,
                    palette,
                    move |_, _, cx| store.update(cx, Store::start),
                )),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(screen)
    }

    fn filters(&self, palette: &Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let store = self.store.read(cx);
        let agents = &store.factory.agents;
        let active = store.filter;
        let options = [
            (None, tr!("Tous", "All")),
            (Some(AgentStatus::Working), tr!("Au travail", "Working")),
            (Some(AgentStatus::Waiting), tr!("Vous attendent", "Waiting for you")),
            (Some(AgentStatus::Blocked), tr!("Bloqués", "Blocked")),
            (Some(AgentStatus::Done), tr!("Terminés", "Done")),
        ];
        let pills: Vec<_> = options
            .into_iter()
            .enumerate()
            .map(|(index, (status, label))| {
                let is_active = status == active;
                let count = status.map_or(agents.len(), |status| count_with(agents, status));
                let (handle, hover) = (self.store.clone(), palette.secondary);
                let (ground, text, border) = if is_active {
                    (palette.primary, palette.primary_foreground, palette.primary)
                } else {
                    (palette.background, palette.foreground, palette.border)
                };
                div()
                    .id(("filter", index))
                    .flex()
                    .flex_none()
                    .h(px(40.0))
                    .items_center()
                    .gap_2()
                    .whitespace_nowrap()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .bg(ground)
                    .px(px(14.0))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text)
                    .cursor_pointer()
                    .keyboard_stop(palette)
                    .aria_label(format!("{label}, {count}"))
                    .aria_toggled(is_active.into())
                    .when(!is_active, |pill| pill.hover(move |style| style.bg(hover)))
                    .on_click(move |_, _, cx| handle.update(cx, |store, cx| store.set_filter(status, cx)))
                    .children(status.map(|status| {
                        // The done dot is the colour of the active pill: it turns to its text colour to stay visible.
                        let is_hidden = is_active && status == AgentStatus::Done;
                        dot(7.0, if is_hidden { text } else { palette.tone(status) })
                    }))
                    .child(label)
                    .child(
                        div()
                            .font_weight(FontWeight::NORMAL)
                            .text_color(if is_active {
                                text.opacity(0.75)
                            } else {
                                palette.muted_foreground
                            })
                            .child(count.to_string()),
                    )
            })
            .collect();
        div()
            .id("filters")
            .flex()
            .min_w_0()
            .gap(px(6.0))
            .overflow_x_scroll()
            .children(pills)
    }

    /// The new version, once one is found; a click opens the settings, where it is installed.
    fn update_banner(&self, palette: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let updater = self.updater.read(cx);
        let version = &updater.available.as_ref()?.version;
        let progress = updater.progress();
        let is_installing = progress.is_some();
        let hover = palette.working.opacity(0.14);
        let name = tr!("Atlas {version} disponible", "Atlas {version} available");
        let banner = div()
            .id("update")
            .flex()
            .min_w_0()
            .h(px(32.0))
            .items_center()
            .gap_2()
            .rounded_full()
            .border_1()
            .border_color(palette.working.opacity(0.25))
            .bg(palette.working.opacity(0.08))
            .pl_3()
            .pr(px(if is_installing { 12.0 } else { 4.0 }))
            .text_size(px(13.0))
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(name.clone())
            .tooltip(tip(name))
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(|shell, _, window, cx| shell.open_settings(window, cx)))
            .child(if is_installing {
                pulsing_dot(6.0, palette.working)
            } else {
                dot(6.0, palette.working).into_any_element()
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(progress.unwrap_or_else(|| tr!("{version} disponible", "{version} available"))),
            )
            .when(!is_installing, |banner| {
                banner.child(
                    div()
                        .flex_none()
                        .rounded_full()
                        .bg(palette.working)
                        .px(px(10.0))
                        .py(px(2.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.primary_foreground)
                        .child(tr!("Mettre à jour", "Update")),
                )
            });
        Some(banner.into_any_element())
    }

    fn header(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        div()
            .flex()
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .items_center()
            .justify_between()
            .gap_3()
            .pl_8()
            .pr_4()
            .border_b_1()
            .border_color(palette.border)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.0))
                    .child(logo(16.0, palette.working))
                    .when(store.factory.is_keeping_awake, |left| {
                        left.child(
                            div()
                                .id("keep-awake")
                                .flex()
                                .size(px(32.0))
                                .items_center()
                                .justify_center()
                                .text_color(palette.subtle)
                                .tooltip(tip(tr!(
                                    "Machine maintenue éveillée. Atlas empêche la mise en veille tant qu'un agent est encore dans son workflow (caffeinate).",
                                    "Machine kept awake. Atlas prevents sleep while an agent is still in its workflow (caffeinate)."
                                )))
                                .child(icon(icons::COFFEE, 16.0)),
                        )
                    })
                    .when(store.is_offline, |left| {
                        left.child(
                            div()
                                .text_size(px(13.0))
                                .text_color(palette.blocked_text)
                                .child(tr!("Hors ligne, reconnexion...", "Offline, reconnecting...")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .when(store.opened_agent().is_none(), |right| right.child(self.filters(palette, cx)))
                    .child(icon_button(
                        "settings",
                        icons::SETTINGS,
                        14.0,
                        40.0,
                        tr!("Paramètres", "Settings"),
                        palette,
                        cx.listener(|shell, _, window, cx| shell.open_settings(window, cx)),
                    ))
                    .children(self.update_banner(palette, cx)),
            )
    }

    fn open_dialog(&self, palette: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let on_close = cx.listener(|shell, _, window, cx| shell.close_dialog(window, cx));
        let (title, width, height, view) = match self.dialog.as_ref()? {
            OpenDialog::Archives(view) => {
                let title = tr!("Workflows archivés", "Archived workflows");
                (title, 560.0, 560.0, view.clone().into_any_element())
            }
            OpenDialog::Settings(view) => {
                let title = tr!("Paramètres", "Settings");
                (title, 760.0, 600.0, view.clone().into_any_element())
            }
        };
        let content = div()
            .flex()
            .flex_col()
            .size_full()
            .child(dialog_head(title, palette, on_close))
            .child(div().flex().flex_col().flex_1().min_h_0().child(view));
        Some(dialog(
            width,
            height,
            &self.dialog_focus,
            palette,
            cx,
            Self::close_dialog,
            content,
        ))
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let store = self.store.read(cx);
        let root = div()
            .relative()
            .flex()
            .size_full()
            .bg(palette.background)
            .text_color(palette.foreground)
            .text_size(px(14.0));
        match &store.gate {
            Gate::Connecting => return root.child(self.gate(None, &palette)),
            Gate::Failed(reason) => return root.child(self.gate(Some(reason), &palette)),
            Gate::Connected => {}
        }
        // Cached: the sphere of the orchestrator never stops, and each of its frames would lay them out again.
        let filling = StyleRefinement::default().size_full();
        let main = if let Some(session) = &self.session {
            session.clone().cached(filling).into_any_element()
        } else if store.factory.is_loaded {
            self.board.clone().cached(filling).into_any_element()
        } else {
            div()
                .size_full()
                .px_8()
                .py_7()
                .bg(palette.board)
                .text_color(palette.muted_foreground)
                .child(tr!("Connexion au daemon...", "Connecting to the daemon..."))
                .into_any_element()
        };
        root.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(self.header(&palette, cx))
                .child(div().flex_1().min_h_0().child(main)),
        )
        .child(self.orchestrator.clone())
        .children(self.open_dialog(&palette, cx))
    }
}
