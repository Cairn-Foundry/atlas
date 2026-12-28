// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the window holds: the startup screen, then the header, the board or a session, and the orchestrator.

use adret::components::button::{Button, IconButton};
use adret::components::navigation::Tabs;
use adret::components::window::{Shell as Frame, TitleBar, ViewHeader};
use adret::icon::IconName;
use adret::metrics::{size, space};
use adret::theme::ActiveTheme as _;
use adret::typography::TextStyles as _;
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, StatefulInteractiveElement, StyleRefinement, Styled, Window, div, px,
};

use crate::archives::ArchivesView;
use crate::board::count_with;
use crate::board_view::BoardView;
use crate::icons::{self, icon, logo};
use crate::model::AgentStatus;
use crate::orchestrator::OrchestratorPanel;
use crate::resident::close_window;
use crate::session_view::SessionView;
use crate::settings::SettingsView;
use crate::store::{Gate, Store};
use crate::theme::Palette;
use crate::ui::{ButtonVariant, button, dialog, dialog_head, tip};
use crate::updater::Updater;

const STARTUP_LOGO_HEIGHT: f32 = 14.0;
/// What the board can be narrowed to, in the order of its tabs.
const FILTERS: [Option<AgentStatus>; 5] = [
    None,
    Some(AgentStatus::Working),
    Some(AgentStatus::Waiting),
    Some(AgentStatus::Blocked),
    Some(AgentStatus::Done),
];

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
            .child(div().text_title().child("Atlas"));
        let screen = match reason {
            None => screen.child(
                div()
                    .text_color(palette.muted_foreground)
                    .child(tr!("Démarrage de l'usine...", "Starting the factory...")),
            ),
            Some(reason) => screen
                .child(div().text_color(palette.destructive).child(reason.to_owned()))
                .child(button(
                    "retry",
                    tr!("Réessayer", "Retry"),
                    ButtonVariant::Primary,
                    false,
                    move |_, _, cx| store.update(cx, Store::start),
                )),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .text_color(palette.foreground)
            .child(screen)
    }

    fn title_bar(&self, cx: &Context<Self>) -> TitleBar {
        let store = self.store.read(cx);
        let glass = cx.theme().glass;
        let mut bar = TitleBar::new().on_close(close_window).start(logo(16.0, glass.ink_high));
        if store.factory.is_keeping_awake {
            bar = bar.start(
                div()
                    .id("keep-awake")
                    .flex()
                    .size(size::CONTROL)
                    .items_center()
                    .justify_center()
                    .text_color(glass.ink_mid)
                    .tooltip(tip(tr!(
                        "Machine maintenue éveillée. Atlas empêche la mise en veille tant qu'un agent est encore dans son workflow (caffeinate).",
                        "Machine kept awake. Atlas prevents sleep while an agent is still in its workflow (caffeinate)."
                    )))
                    .child(icon(icons::COFFEE, 16.0)),
            );
        }
        if store.is_offline {
            bar = bar.start(
                div()
                    .flex()
                    .items_center()
                    .gap(space::S2)
                    .text_label()
                    .text_color(glass.ink_high)
                    .child(icon(icons::WARNING, 16.0))
                    .child(tr!("Hors ligne, reconnexion...", "Offline, reconnecting...")),
            );
        }
        if let Some(update) = self.update_button(cx) {
            bar = bar.end(update);
        }
        bar.end(
            IconButton::new("settings", IconName::Settings, tr!("Paramètres", "Settings"))
                .on_glass()
                .on_click(cx.listener(|shell, _, window, cx| shell.open_settings(window, cx))),
        )
    }

    /// The new version, once one is found; a click opens the settings, where it is installed.
    fn update_button(&self, cx: &Context<Self>) -> Option<Button> {
        let updater = self.updater.read(cx);
        let version = &updater.available.as_ref()?.version;
        let label = updater
            .progress()
            .unwrap_or_else(|| tr!("Mettre à jour vers {version}", "Update to {version}"));
        Some(
            Button::new("update", label)
                .variant(ButtonVariant::Outline)
                .on_glass()
                .on_click(cx.listener(|shell, _, window, cx| shell.open_settings(window, cx))),
        )
    }

    /// The name of the board, and the statuses its agents can be sorted by.
    fn board_header(&self, cx: &Context<Self>) -> ViewHeader {
        let store = self.store.read(cx);
        let agents = &store.factory.agents;
        let labels = FILTERS.map(|status| {
            let label = match status {
                None => tr!("Tous", "All"),
                Some(AgentStatus::Working) => tr!("Au travail", "Working"),
                Some(AgentStatus::Waiting) => tr!("Vous attendent", "Waiting for you"),
                Some(AgentStatus::Blocked) => tr!("Bloqués", "Blocked"),
                Some(AgentStatus::Done) => tr!("Terminés", "Done"),
            };
            let count = status.map_or(agents.len(), |status| count_with(agents, status));
            format!("{label} {count}")
        });
        let picked = FILTERS
            .iter()
            .position(|status| *status == store.filter)
            .unwrap_or_default();
        let handle = self.store.clone();
        let filters = Tabs::new(
            "filters",
            tr!("Filtrer les agents", "Filter the agents"),
            labels,
            picked,
        )
        .on_change(move |index, _, cx| {
            handle.update(cx, |store, cx| store.set_filter(FILTERS[index], cx));
        });
        ViewHeader::new(tr!("Usine", "Factory")).tabs(filters)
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
        let gate = match &self.store.read(cx).gate {
            Gate::Connecting => Some(self.gate(None, &palette)),
            Gate::Failed(reason) => Some(self.gate(Some(reason), &palette)),
            Gate::Connected => None,
        };
        let root = div().relative().size_full();
        if let Some(gate) = gate {
            return root.child(Frame::new(gate).title_bar(TitleBar::new().on_close(close_window)));
        }
        // Cached: the sphere of the orchestrator never stops, and each of its frames would lay them out again.
        let filling = StyleRefinement::default().size_full();
        let header = match &self.session {
            Some(session) => session.update(cx, |session, cx| session.view_header(cx)),
            None => Some(self.board_header(cx)),
        };
        let main = if let Some(session) = &self.session {
            session.clone().cached(filling).into_any_element()
        } else if self.store.read(cx).factory.is_loaded {
            self.board.clone().cached(filling).into_any_element()
        } else {
            div()
                .size_full()
                .px_8()
                .py_7()
                .text_color(palette.muted_foreground)
                .child(tr!("Connexion au daemon...", "Connecting to the daemon..."))
                .into_any_element()
        };
        let content = div()
            .flex()
            .size_full()
            .text_color(palette.foreground)
            .child(div().flex_1().min_w_0().h_full().child(main))
            .child(self.orchestrator.clone());
        let mut frame = Frame::new(content).title_bar(self.title_bar(cx));
        if let Some(header) = header {
            frame = frame.header(header);
        }
        // Beside the frame, not in it: the frame takes Tab for itself, and would lead it out of the dialog.
        root.child(frame).children(self.open_dialog(&palette, cx))
    }
}
