// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The settings of the factory: language and theme, projects, memory, bricks in service, tools of the machine, usage.

mod bricks;
mod general;
mod projects;
mod rows;
mod tools;

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adret::icon::IconName;
use atlas_i18n::tr;
use atlas_link::routes;

use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Task, Window, div, px,
};
use serde::de::DeserializeOwned;

use crate::accounts::AccountCards;
use crate::behaviour;
use crate::habits::HabitsView;
use crate::model::{DaemonHealth, ProjectView, ToolView};
use crate::navigation::{ListRow, list_row};
use crate::projects::ProjectPicker;
use crate::settings_usage::UsageView;
use crate::store::{Section, Store};
use crate::theme::{Palette, text};
use crate::ui::{disc, drag_area, link};
use crate::updater::Updater;

pub use rows::{failed_line, muted_line};

const DESCRIPTION_LINES: usize = 2;

/// What the daemon was asked for when a tab opened.
pub enum Loaded<T> {
    Loading,
    Failed,
    Read(T),
}

impl<T> Loaded<T> {
    fn value(&self) -> Option<&T> {
        match self {
            Self::Read(value) => Some(value),
            Self::Loading | Self::Failed => None,
        }
    }

    /// Takes the answer of a new read; one that failed keeps what was read before.
    fn receive(&mut self, answer: Option<T>) {
        match answer {
            Some(value) => *self = Self::Read(value),
            None if self.value().is_none() => *self = Self::Failed,
            None => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    General,
    Tone,
    Autonomy,
    Habits,
    Projects,
    Memory,
    Bricks,
    Tools,
    Usage,
}

impl Tab {
    const ALL: [Self; 9] = [
        Self::General,
        Self::Tone,
        Self::Autonomy,
        Self::Habits,
        Self::Projects,
        Self::Memory,
        Self::Bricks,
        Self::Tools,
        Self::Usage,
    ];

    fn label(self) -> String {
        match self {
            Self::General => tr!("Général", "General"),
            Self::Tone => tr!("Le ton", "Tone"),
            Self::Autonomy => tr!("Autonomie", "Autonomy"),
            Self::Habits => tr!("Habitudes", "Habits"),
            Self::Projects => tr!("Projets", "Projects"),
            Self::Memory => tr!("Mémoire", "Memory"),
            Self::Bricks => "Workflow".to_owned(),
            Self::Tools => tr!("Outils", "Tools"),
            Self::Usage => tr!("Utilisation", "Usage"),
        }
    }

    fn note(self) -> String {
        match self {
            Self::General => tr!("Langue, apparence, accueil", "Language, appearance, welcome"),
            Self::Tone => tr!("La façon dont Atlas vous parle", "How Atlas speaks to you"),
            Self::Autonomy => tr!("Ce qu'Atlas fait sans demander", "What Atlas does without asking"),
            Self::Habits => tr!("Ce qu'Atlas fait de lui-même", "What Atlas does by itself"),
            Self::Projects => tr!("Où Atlas peut travailler", "Where Atlas can work"),
            Self::Memory => tr!("Ce qu'Atlas retient", "What Atlas remembers"),
            Self::Bricks => tr!("Les briques des agents", "The bricks of the agents"),
            Self::Tools => tr!("Ce dont Atlas se sert", "What Atlas relies on"),
            Self::Usage => tr!("Le quota gardé pour vous", "The quota kept for you"),
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::General => IconName::Settings,
            Self::Tone => IconName::Chat,
            Self::Autonomy => IconName::Play,
            Self::Habits => IconName::Calendar,
            Self::Projects => IconName::Folder,
            Self::Memory => IconName::File,
            Self::Bricks => IconName::Components,
            Self::Tools => IconName::Plug,
            Self::Usage => IconName::Tokens,
        }
    }
}

pub struct SettingsView {
    store: Entity<Store>,
    updater: Entity<Updater>,
    tab: Tab,
    version: Loaded<DaemonHealth>,
    tools: Loaded<Vec<ToolView>>,
    is_checking_tools: bool,
    has_tools_failed: bool,
    projects: Loaded<Vec<ProjectView>>,
    has_projects_failed: bool,
    /// What of the factory the list of projects depends on, as it was when last read.
    projects_key: Vec<String>,
    notes: Loaded<Vec<String>>,
    usage: Option<Entity<UsageView>>,
    habits: Entity<HabitsView>,
    accounts: Entity<AccountCards>,
    picker: Entity<ProjectPicker>,
    /// The refusal of the last change of a brick, on the row of that brick.
    brick_failure: Option<(String, String)>,
    pending_brick: Option<String>,
    expanded_brick: Option<String>,
    /// The bricks whose description does not fit in the lines it is given, as last measured.
    clamped_bricks: Rc<RefCell<HashSet<String>>>,
    reading_projects: Task<()>,
    reading_notes: Task<()>,
    reading_tools: Task<()>,
}

impl SettingsView {
    pub fn new(store: Entity<Store>, updater: Entity<Updater>, tab: Tab, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, _, cx| {
            if this.tab == Tab::Projects && this.projects_key != this.current_projects_key(cx) {
                this.read_projects(cx);
            }
            cx.notify();
        })
        .detach();
        cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        let mut view = Self {
            habits: cx.new(|cx| HabitsView::new(store.clone(), cx)),
            accounts: cx.new(|cx| AccountCards::new(store.clone(), cx)),
            picker: cx.new(|cx| ProjectPicker::new(store.clone(), cx)),
            store,
            updater,
            tab: Tab::General,
            version: Loaded::Loading,
            tools: Loaded::Loading,
            is_checking_tools: false,
            has_tools_failed: false,
            projects: Loaded::Loading,
            has_projects_failed: false,
            projects_key: Vec::new(),
            notes: Loaded::Loading,
            usage: None,
            brick_failure: None,
            pending_brick: None,
            expanded_brick: None,
            clamped_bricks: Rc::default(),
            reading_projects: Task::ready(()),
            reading_notes: Task::ready(()),
            reading_tools: Task::ready(()),
        };
        view.read(routes::HEALTH, cx, |this, answer| {
            this.version = answer.map_or(Loaded::Failed, Loaded::Read);
        })
        .detach();
        view.check_tools(cx);
        view.show_tab(tab, cx);
        view
    }

    fn read<T: DeserializeOwned + Send + 'static>(
        &self,
        path: &'static str,
        cx: &Context<Self>,
        keep: impl FnOnce(&mut Self, Option<T>) + 'static,
    ) -> Task<()> {
        let answer = self.store.read(cx).request(cx, move |client| client.get(path));
        cx.spawn(async move |this, cx| {
            let answer = answer.await.ok();
            let _ = this.update(cx, |this, cx| {
                keep(this, answer);
                cx.notify();
            });
        })
    }

    /// The last answer stays shown while a new check runs, and after one that fails.
    fn check_tools(&mut self, cx: &mut Context<Self>) {
        self.is_checking_tools = true;
        cx.notify();
        self.reading_tools = self.read(routes::TOOLS, cx, |this, answer| {
            this.is_checking_tools = false;
            this.has_tools_failed = answer.is_none();
            this.tools.receive(answer);
        });
    }

    /// Who is on the board and in which projects, with the projects themselves: what changes the
    /// list. The other updates of the agents are frequent, and change nothing here.
    fn current_projects_key(&self, cx: &App) -> Vec<String> {
        let factory = &self.store.read(cx).factory;
        let projects = factory.projects.iter().map(|project| project.name.clone());
        let agents = factory
            .agents
            .iter()
            .map(|agent| format!("{} {} {:?}", agent.id, agent.repo_name, agent.extra_repos));
        projects.chain(agents).collect()
    }

    fn read_projects(&mut self, cx: &mut Context<Self>) {
        self.projects_key = self.current_projects_key(cx);
        self.has_projects_failed = false;
        self.reading_projects = self.read(routes::REPOS, cx, |this, answer| {
            this.has_projects_failed = answer.is_none();
            this.projects.receive(answer);
        });
    }

    fn read_notes(&mut self, cx: &mut Context<Self>) {
        self.reading_notes = self.read(routes::NOTES, cx, |this, answer| {
            this.notes = answer.map_or(Loaded::Failed, Loaded::Read);
        });
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.usage = None;
        match tab {
            Tab::General | Tab::Tone | Tab::Autonomy | Tab::Habits | Tab::Bricks | Tab::Tools => {}
            Tab::Projects => self.read_projects(cx),
            Tab::Memory => self.read_notes(cx),
            Tab::Usage => self.usage = Some(cx.new(|cx| UsageView::new(self.store.clone(), cx))),
        }
        cx.notify();
    }

    fn autonomy(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = &self.store;
        let failure = behaviour::failure(store.read(cx));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .px_6()
            .py_4()
            .children(failure.map(|failure| muted_line(failure, palette).text_color(palette.blocked_text)))
            .child(behaviour::freedoms_card(store, palette, cx).max_w_full())
            .child(behaviour::sessions_card(store, palette, cx).max_w_full())
            .child(behaviour::permissions_card(store, palette, cx).max_w_full())
    }

    fn habits(&self, palette: &Palette) -> Div {
        let store = self.store.clone();
        let ask = link(
            "ask-habit".to_owned(),
            tr!("Le demander dans le fil principal", "Asking in the main thread"),
            palette,
        )
        .on_click(move |_, _, cx| {
            store.update(cx, |store, cx| {
                store.thread = None;
                store.show_section(Section::Channels, cx);
            });
        });
        div()
            .flex()
            .flex_col()
            .gap_5()
            .px_6()
            .py_4()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_1()
                    .child(tr!(
                        "Dites avec vos mots ce qu'Atlas doit faire de lui-même.",
                        "Say in your words what Atlas must do by itself."
                    ))
                    .child(ask)
                    .child(tr!("revient au même.", "does the same.")),
            )
            .child(self.habits.clone())
    }

    fn tone(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        div()
            .px_6()
            .py_4()
            .child(behaviour::tone_card(&self.store, palette, cx).max_w_full())
    }

    /// The tabs, in place of the channels.
    pub fn tab_list(&self, cx: &Context<Self>) -> Div {
        let palette = Palette::of(cx);
        let tabs = Tab::ALL.into_iter().enumerate().map(|(index, tab)| {
            let row = ListRow {
                id: SharedString::from(format!("tab:{index}")),
                mark: disc(tab.icon(), 32.0, palette.floating, palette.foreground).into_any_element(),
                title: tab.label(),
                note: tab.note(),
                note_color: palette.muted_foreground,
                is_shown: tab == self.tab,
                is_large: false,
            };
            let on_click = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.show_tab(tab, cx));
            div().flex().child(list_row(row, &palette, on_click))
        });
        div().flex().flex_col().gap(px(2.0)).children(tabs)
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let content = match self.tab {
            Tab::General => self.general(&palette, cx),
            Tab::Tone => self.tone(&palette, cx),
            Tab::Autonomy => self.autonomy(&palette, cx),
            Tab::Habits => self.habits(&palette),
            Tab::Projects => self.projects(&palette, cx),
            Tab::Memory => self.memory(&palette, cx),
            Tab::Bricks => self.bricks(&palette, cx),
            Tab::Tools => self.tools(&palette, cx),
            Tab::Usage => div()
                .child(
                    div()
                        .px_6()
                        .py_4()
                        .child(behaviour::limits_card(&self.store, &palette, cx).max_w_full()),
                )
                .children(self.usage.clone()),
        };
        let bar = div()
            .flex()
            .flex_none()
            .flex_col()
            .px_6()
            .py(px(14.0))
            .border_b_1()
            .border_color(palette.line)
            .child(
                div()
                    .text_size(text::HEADING)
                    .line_height(px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Réglages", "Settings")),
            )
            .child(
                div()
                    .text_size(text::LABEL)
                    .line_height(px(17.0))
                    .text_color(palette.muted_foreground)
                    .child(tr!(
                        "Adaptez Atlas à votre façon de travailler",
                        "Fit Atlas to the way you work"
                    )),
            );
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(drag_area(bar, "settings-header", window, cx))
            .child(
                div()
                    .id(("settings", self.tab as usize))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .mx_auto()
                            .w_full()
                            .max_w(px(768.0))
                            .py_6()
                            .child(
                                div()
                                    .px_6()
                                    .pb_2()
                                    .text_size(px(26.0))
                                    .line_height(px(32.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.tab.label()),
                            )
                            .child(content),
                    ),
            )
    }
}
