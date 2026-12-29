// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The settings of the factory: language and theme, projects, memory, bricks in service, tools of the machine, usage.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adret::components::choice::Switch;
use adret::icon::IconName;
use atlas_i18n::{Language, tr};
use atlas_link::routes;

use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, Entity, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, Role, SharedString, StatefulInteractiveElement, Styled, Task, TextRun,
    Window, canvas, div, font, prelude::FluentBuilder, px,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::behaviour;
use crate::factory::count_with;
use crate::habits::HabitsView;
use crate::jira::JiraCard;
use crate::model::{AgentStatus, BrickSummary, DaemonHealth, OnboardingStep, ProjectView, ToolId, ToolState, ToolView};
use crate::navigation::{ListRow, list_row};
use crate::preferences::Preferences;
use crate::projects::ProjectPicker;
use crate::settings_usage::UsageView;
use crate::store::{Section, Store};
use crate::theme::{self, MONO_FONT, Palette, SANS_FONT, text};
use crate::ui::{ButtonVariant, KeyboardStop as _, button, disc, dot, drag_area, link, segments, tag, tip};
use crate::updater::{Phase, Updater};

const CACHE_TTLS: [&str; 2] = ["5m", "1h"];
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
    jira: Entity<JiraCard>,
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

pub fn muted_line(text: impl Into<SharedString>, palette: &Palette) -> Div {
    div()
        .text_size(text::SMALL)
        .text_color(palette.muted_foreground)
        .child(text.into())
}

pub fn failed_line(
    text: String,
    palette: &Palette,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(muted_line(text, palette).text_color(palette.blocked_text))
        .child(button(
            "retry",
            tr!("Réessayer", "Try again"),
            ButtonVariant::Outline,
            false,
            on_retry,
        ))
}

/// What a tab is about, above its content.
fn hint(content: impl IntoElement, palette: &Palette) -> Div {
    div()
        .text_size(text::SMALL)
        .text_color(palette.muted_foreground)
        .child(content)
        .flex_none()
        .border_b_1()
        .border_color(palette.line)
        .px_6()
        .py_3()
}

fn note_list(notes: &[String]) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .text_size(text::SMALL)
        .children(notes.iter().map(|note| {
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(div().flex_none().child("\u{2022}"))
                .child(div().min_w_0().child(note.clone()))
        }))
}

/// A setting: its name and what it changes on the left, its control on the right.
fn setting_row(label: String, hint: Div, control: Option<AnyElement>, is_first: bool, palette: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_6()
        .py_4()
        .when(!is_first, |row| row.border_t_1().border_color(palette.line))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(text::LABEL)
                        .font_weight(FontWeight::MEDIUM)
                        .child(label),
                )
                .child(hint),
        )
        .children(control)
}

struct ToolText {
    name: &'static str,
    purpose: String,
    ready: String,
    install: String,
    login: Option<&'static str>,
}

fn tool_text(id: ToolId) -> ToolText {
    match id {
        ToolId::Claude => ToolText {
            name: "Claude Code",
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
            name: "caffeinate",
            purpose: tr!(
                "Garde la machine éveillée tant que des agents travaillent.",
                "Keeps the machine awake while agents work."
            ),
            ready: tr!("Disponible", "Available"),
            install: tr!(
                "Sans lui, la machine peut se mettre en veille pendant que les agents travaillent.",
                "Without it, the machine may go to sleep while the agents work."
            ),
            login: None,
        },
        ToolId::Gh => ToolText {
            name: "GitHub CLI",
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
            name: "GitLab CLI",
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

fn change_memory_hint() -> String {
    tr!(
        "Pour changer la mémoire, demandez-le à l'orchestrateur.",
        "To change the memory, ask the orchestrator."
    )
}

/// Notes whether the description of a brick needs more lines than it is given at this width.
fn measure_description(
    brick_id: String,
    text: String,
    clamped: Rc<RefCell<HashSet<String>>>,
    view: gpui_kit::EntityId,
) -> impl IntoElement {
    canvas(
        move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let run = TextRun {
                len: text.len(),
                font: font(SANS_FONT),
                color: gpui_kit::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let lines = window
                .text_system()
                .shape_text(text.into(), px(12.0), &[run], Some(bounds.size.width), None);
            let count: usize = lines.map_or(0, |lines| {
                lines.iter().map(|line| line.wrap_boundaries().len() + 1).sum()
            });
            let has_changed = if count > DESCRIPTION_LINES {
                clamped.borrow_mut().insert(brick_id)
            } else {
                clamped.borrow_mut().remove(&brick_id)
            };
            if has_changed {
                cx.defer(move |cx| cx.notify(view));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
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
            jira: cx.new(|cx| JiraCard::new(store.clone(), cx)),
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

    fn choose_language(&self, language: Language, cx: &mut Context<Self>) {
        let previous = atlas_i18n::current();
        if language == previous {
            return;
        }
        self.store.update(cx, |store, cx| store.show_language(language, cx));
        let body = json!({ "language": language });
        let answer = self
            .store
            .read(cx)
            .request(cx, move |client| client.post(routes::LANGUAGE, Some(&body)));
        let store = self.store.downgrade();
        cx.spawn(async move |_, cx| {
            // The daemon refused: its language is still the one before.
            if answer.await.is_err() {
                let _ = store.update(cx, |store, cx| store.show_language(previous, cx));
            }
        })
        .detach();
    }

    fn update_row(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let updater = self.updater.read(cx);
        let is_idle = updater.phase == Phase::Idle;
        let status = if !updater.is_enabled() {
            tr!(
                "Cette version d'Atlas ne reçoit pas de mises à jour.",
                "This build of Atlas receives no updates."
            )
        } else if let Some(progress) = updater.progress() {
            progress
        } else if updater.phase == Phase::Checking {
            tr!("Recherche en cours...", "Checking...")
        } else if let Some(available) = &updater.available {
            tr!("Atlas {} est disponible.", "Atlas {} is available.", available.version)
        } else if let Some(checked_at) = updater.checked_at {
            let time = checked_at.format("%H:%M");
            tr!(
                "Atlas est à jour. Dernière vérification à {time}.",
                "Atlas is up to date. Last checked at {time}."
            )
        } else {
            tr!(
                "Atlas cherche une nouvelle version au démarrage, puis toutes les six heures.",
                "Atlas looks for a new version at start, then every six hours."
            )
        };
        let working = count_with(&self.store.read(cx).factory.agents, AgentStatus::Working);
        let stopped = match working {
            _ if !is_idle || updater.available.is_none() => None,
            0 => None,
            1 => Some(tr!(
                "L'agent au travail sera arrêté ; vous pourrez le reprendre après le redémarrage.",
                "The agent at work will be stopped; you can resume it after the restart."
            )),
            _ => Some(tr!(
                "Les {working} agents au travail seront arrêtés ; vous pourrez les reprendre après le redémarrage.",
                "The {working} agents at work will be stopped; you can resume them after the restart."
            )),
        };
        let release_page = updater
            .available
            .as_ref()
            .and_then(|available| available.release_page.clone());
        let hover = palette.muted_foreground;
        let about = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                muted_line(status, palette)
                    .flex()
                    .flex_wrap()
                    .gap_x_1()
                    .children(release_page.map(|page| {
                        div()
                            .id("release-page")
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.foreground)
                            .underline()
                            .cursor_pointer()
                            .keyboard_stop(palette)
                            .role(Role::Link)
                            .hover(move |style| style.text_color(hover))
                            .on_click(move |_, _, cx| cx.open_url(&page))
                            .child(tr!("Voir les nouveautés", "See what's new"))
                    })),
            )
            .children(stopped.map(|stopped| muted_line(stopped, palette).text_color(palette.waiting_text)))
            .children(
                updater
                    .failure
                    .clone()
                    .map(|failure| muted_line(failure, palette).text_color(palette.blocked_text)),
            );
        let control = if updater.available.is_some() {
            button(
                "install-update",
                tr!("Installer et redémarrer", "Install and restart"),
                ButtonVariant::Primary,
                !is_idle,
                cx.listener(|this, _, _, cx| this.updater.update(cx, Updater::install)),
            )
        } else {
            button(
                "check-update",
                tr!("Rechercher", "Check now"),
                ButtonVariant::Outline,
                !is_idle,
                cx.listener(|this, _, _, cx| this.updater.update(cx, |updater, cx| updater.check(false, cx))),
            )
        };
        setting_row(
            tr!("Mise à jour", "Update"),
            about,
            updater.is_enabled().then(|| control.into_any_element()),
            false,
            palette,
        )
    }

    fn general(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let languages = segments(
            "language",
            tr!("Langue", "Language"),
            ["Français".to_owned(), "English".to_owned()],
            Language::ALL
                .iter()
                .position(|language| *language == atlas_i18n::current()),
            cx.listener(|this, picked: &usize, _, cx| this.choose_language(Language::ALL[*picked], cx)),
        );
        let themes = segments(
            "theme",
            tr!("Thème", "Theme"),
            [tr!("Clair", "Light"), tr!("Sombre", "Dark")],
            Some(usize::from(palette.is_dark)),
            |picked, _, cx| {
                let is_dark = *picked == 1;
                Preferences::change(cx, |preferences| preferences.is_dark = Some(is_dark));
                theme::show(is_dark, cx);
            },
        );
        let version = match &self.version {
            Loaded::Loading => "...".to_owned(),
            Loaded::Failed => tr!("Inconnue", "Unknown"),
            Loaded::Read(health) => format!("Atlas {}", health.version),
        };
        let version = div()
            .font_family(MONO_FONT)
            .text_size(text::LABEL)
            .text_color(palette.subtle)
            .child(version);
        div()
            .flex()
            .flex_col()
            .px_6()
            .py_2()
            .child(setting_row(
                tr!("Langue", "Language"),
                muted_line(
                    tr!(
                        "La langue de l'interface, de l'orchestrateur et des agents.",
                        "The language of the interface, the orchestrator and the agents."
                    ),
                    palette,
                ),
                Some(languages.into_any_element()),
                true,
                palette,
            ))
            .child(setting_row(
                tr!("Thème", "Theme"),
                muted_line(tr!("Retenu sur cette machine.", "Kept on this machine."), palette),
                Some(themes.into_any_element()),
                false,
                palette,
            ))
            .child(setting_row(
                tr!("Accueil", "Welcome"),
                muted_line(
                    tr!(
                        "Les cinq étapes de la mise en route, avec vos réglages actuels.",
                        "The five steps of getting started, with your current settings."
                    ),
                    palette,
                ),
                Some(
                    button(
                        "replay-welcome",
                        tr!("Rejouer l'accueil", "Play the welcome again"),
                        ButtonVariant::Outline,
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |store, cx| {
                                store.set_onboarding(OnboardingStep::Discover, cx);
                                store.open_thread(None, cx);
                            });
                        }),
                    )
                    .into_any_element(),
                ),
                false,
                palette,
            ))
            .child(setting_row(
                "Version".to_owned(),
                muted_line(
                    tr!("La version d'Atlas qui tourne.", "The version of Atlas that runs."),
                    palette,
                ),
                Some(version.into_any_element()),
                false,
                palette,
            ))
            .child(self.update_row(palette, cx))
    }

    fn projects(&self, palette: &Palette, cx: &Context<Self>) -> Div {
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

    fn memory(&self, palette: &Palette, cx: &Context<Self>) -> Div {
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

    /// One change at a time: the snapshot the daemon sends after it moves the control.
    fn change_brick(&mut self, brick_id: &str, route: &str, body: Value, cx: &mut Context<Self>) {
        if self.pending_brick.is_some() {
            return;
        }
        self.brick_failure = None;
        self.pending_brick = Some(brick_id.to_owned());
        cx.notify();
        let path = routes::path(route, &[brick_id]);
        let answer = self
            .store
            .read(cx)
            .request(cx, move |client| client.post(&path, Some(&body)));
        let brick_id = brick_id.to_owned();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.pending_brick = None;
                if let Err(error) = answer {
                    let reason = error.message_or(tr!(
                        "Le changement n'a pas abouti. Le daemon répond-il ?",
                        "The change did not go through. Is the daemon answering?"
                    ));
                    this.brick_failure = Some((brick_id, reason));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn description(&self, brick: &BrickSummary, palette: &Palette, cx: &Context<Self>) -> Div {
        let is_expanded = self.expanded_brick.as_ref() == Some(&brick.id);
        let has_more = is_expanded || self.clamped_bricks.borrow().contains(&brick.id);
        let (brick_id, strong) = (brick.id.clone(), palette.foreground);
        let clamped = Rc::clone(&self.clamped_bricks);
        div()
            .flex()
            .flex_col()
            .items_start()
            .child(
                muted_line(brick.description.clone(), palette)
                    .relative()
                    .w_full()
                    .when(!is_expanded, |text| text.line_clamp(DESCRIPTION_LINES))
                    .child(measure_description(
                        brick.id.clone(),
                        brick.description.clone(),
                        clamped,
                        cx.entity_id(),
                    )),
            )
            .when(has_more, |column| {
                column.child(
                    div()
                        .id(SharedString::from(format!("more:{}", brick.id)))
                        .text_size(text::SMALL)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.subtle)
                        .cursor_pointer()
                        .keyboard_stop(palette)
                        .hover(move |style| style.text_color(strong).underline())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.expanded_brick = (!is_expanded).then(|| brick_id.clone());
                            cx.notify();
                        }))
                        .child(if is_expanded {
                            tr!("Voir moins", "Show less")
                        } else {
                            tr!("Voir plus", "Show more")
                        }),
                )
            })
    }

    fn brick_row(&self, brick: &BrickSummary, is_first: bool, palette: &Palette, cx: &Context<Self>) -> Div {
        let failure = self.brick_failure.as_ref().filter(|(id, _)| *id == brick.id);
        let effort = brick
            .effort
            .as_ref()
            .map(|effort| tag(format!("Effort {effort}"), palette));
        let watch = brick
            .is_watch
            .then(|| tag(tr!("Exécutée par Atlas", "Run by Atlas"), palette));
        let cache = brick.cache_ttl.as_ref().map(|ttl| {
            let brick_id = brick.id.clone();
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_size(text::TINY)
                        .text_color(palette.muted_foreground)
                        .child("Cache"),
                )
                .child(segments(
                    SharedString::from(format!("cache:{}", brick.id)),
                    tr!("Durée du cache", "Cache lifetime"),
                    ["5 min".to_owned(), "1 h".to_owned()],
                    CACHE_TTLS.iter().position(|option| option == ttl),
                    cx.listener(move |this, picked: &usize, _, cx| {
                        let body = json!({ "cacheTtl": CACHE_TTLS[*picked] });
                        this.change_brick(&brick_id, routes::BRICK_CACHE_TTL, body, cx);
                    }),
                ))
        });
        let (brick_id, settings) = (brick.id.clone(), cx.entity());
        div()
            .flex()
            .items_start()
            .gap_4()
            .py_3()
            .when(!is_first, |row| row.border_t_1().border_color(palette.line))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .when(brick.is_disabled, |text| text.opacity(0.6))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap_x_2()
                            .text_size(text::LABEL)
                            .font_weight(FontWeight::MEDIUM)
                            .child(brick.name.clone())
                            .child(
                                div()
                                    .font_family(MONO_FONT)
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(text::TINY)
                                    .text_color(palette.muted_foreground)
                                    .child(brick.id.clone()),
                            )
                            .children(effort)
                            .children(watch),
                    )
                    .child(self.description(brick, palette, cx))
                    .children(failure.map(|(_, reason)| {
                        muted_line(reason.clone(), palette)
                            .mt_1()
                            .text_color(palette.blocked_text)
                    })),
            )
            .children(cache)
            .child(
                Switch::new(
                    SharedString::from(format!("brick:{}", brick.id)),
                    brick.name.clone(),
                    !brick.is_disabled,
                )
                .without_label()
                .on_change(move |is_enabled, _, cx| {
                    settings.update(cx, |this, cx| {
                        this.change_brick(&brick_id, routes::BRICK_ENABLED, json!({ "isEnabled": is_enabled }), cx);
                    });
                }),
            )
    }

    fn bricks(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let mut bricks: Vec<_> = self.store.read(cx).factory.bricks.iter().collect();
        bricks.sort_by_cached_key(|brick| brick.name.to_lowercase());
        let rows = bricks
            .into_iter()
            .enumerate()
            .map(|(index, brick)| self.brick_row(brick, index == 0, palette, cx));
        div()
            .child(hint(
                tr!(
                    "Une brique désactivée n'entre plus dans aucun nouveau parcours ; les agents qui l'ont déjà la gardent. Le cache est la durée de vie du cache de prompt des prochaines sessions de la brique.",
                    "A disabled brick joins no new workflow; the agents that already have it keep it. The cache is how long the prompt cache of the next sessions of the brick lives."
                ),
                palette,
            ))
            .child(div().px_6().pb_4().children(rows))
    }

    fn tools(&self, palette: &Palette, cx: &Context<Self>) -> Div {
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
            .child(div().px_6().pb_4().child(self.jira.clone()))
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
