// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tasks: those of the user, those Atlas does and in which order, those that wait, and the sheet of one of them.

use std::sync::Arc;

use adret::components::text_input::{InputEvent, TextInput};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use chrono::{DateTime, Days, Local, NaiveTime, SecondsFormat, TimeZone, Utc};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight,
    Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use crate::factory::{Factory, is_new_task, is_waiting};
use crate::groups::{self, Sections};
use crate::markdown::{is_external_link, markdown, plain_text};
use crate::model::{
    ChannelState, ChannelView, DigestState, LaunchCondition, MessageRole, TaskAuthor, TaskKind, TaskPriority,
    TaskState, TaskView,
};
use crate::navigation::{news_dot, search_field};
use crate::preferences::Preferences;
use crate::store::{LanguageChanged, Store};
use crate::theme::{Palette, text};
use crate::ui::{
    KeyboardStop as _, Pill, call_pill, context_menu, disc, drag_area, empty_list, group_header, link, menu_row,
    nothing_found, pill, pulsing_dot, round_button, scrolling_list, send_button, signal_bars, tip,
};
use crate::{channel_text, format};

const COLUMN_WIDTH: f32 = 720.0;
const NEW_TASK: &str = "new-task";
/// When a task put off to a day comes back.
const MORNING: NaiveTime = NaiveTime::from_hms_opt(9, 0, 0).unwrap();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    /// What the user has to do.
    Open,
    /// What Atlas does without him.
    Autonomy,
    Ended,
}

fn is_ended(state: TaskState) -> bool {
    matches!(state, TaskState::Done | TaskState::Dropped)
}

/// Whether the user can still begin it, put it off or give it up.
fn can_be_started(state: TaskState) -> bool {
    matches!(state, TaskState::Planned | TaskState::Waiting | TaskState::Yours)
}

/// The groups of the list, by who has the hand, in the order they are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    /// The user answers or decides, on the sheet itself, before anything starts.
    Yours,
    /// The work is under way, and its channel waits for him.
    Channel,
    /// Atlas finds them no longer worth doing: they are given up together.
    Outdated,
    Atlas,
    Waiting,
    Done,
    Dropped,
}

const GROUPS: [Group; 7] = [
    Group::Yours,
    Group::Channel,
    Group::Outdated,
    Group::Atlas,
    Group::Waiting,
    Group::Done,
    Group::Dropped,
];

impl Group {
    fn tab(self) -> Tab {
        match self {
            Self::Yours | Self::Channel | Self::Outdated => Tab::Open,
            Self::Atlas | Self::Waiting => Tab::Autonomy,
            Self::Done | Self::Dropped => Tab::Ended,
        }
    }
}

/// The name a group keeps its place under.
fn group_key(group: Group) -> String {
    format!("{group:?}")
}

fn group_keys() -> Vec<String> {
    GROUPS.map(group_key).to_vec()
}

fn group_of(task: &TaskView, channel: Option<&ChannelView>) -> Group {
    match task.state {
        TaskState::Yours if task.is_outdated => Group::Outdated,
        TaskState::Yours => Group::Yours,
        // Closing the task is up to the user, even when nothing of it waits for a review.
        TaskState::Running if channel.is_some_and(|it| is_waiting(it) || it.state == ChannelState::Done) => {
            Group::Channel
        }
        TaskState::Running | TaskState::Planned => Group::Atlas,
        TaskState::Waiting => Group::Waiting,
        TaskState::Done => Group::Done,
        TaskState::Dropped => Group::Dropped,
    }
}

fn group_in(task: &TaskView, factory: &Factory) -> Group {
    let channel = task.channel_id.as_deref().and_then(|id| factory.channel(id));
    group_of(task, channel.map(AsRef::as_ref))
}

fn priority_label(priority: TaskPriority) -> String {
    match priority {
        TaskPriority::High => tr!("Priorité haute", "High priority"),
        TaskPriority::Normal => tr!("Priorité normale", "Normal priority"),
        TaskPriority::Low => tr!("Priorité basse", "Low priority"),
    }
}

/// The priority at a glance, in the manner of the risk of a merge request.
fn priority_bars(priority: TaskPriority, scale: f32, palette: &Palette) -> Div {
    let (lit, color) = match priority {
        TaskPriority::High => (3, palette.blocked_text),
        TaskPriority::Normal => (2, palette.waiting_text),
        TaskPriority::Low => (1, palette.subtle),
    };
    signal_bars(lit, 3, scale, color, palette)
}

fn group_title(group: Group) -> (IconName, String) {
    match group {
        Group::Yours => (IconName::Edit, tr!("À cadrer", "To frame")),
        Group::Channel => (
            IconName::Chat,
            tr!("À voir dans leur channel", "To look at in their channel"),
        ),
        Group::Outdated => (IconName::Inbox, tr!("Dépassées", "Outdated")),
        Group::Atlas => (IconName::Agent, tr!("Atlas s'en charge", "Atlas takes care of it")),
        Group::Waiting => (IconName::Clock, tr!("En attente", "Waiting")),
        Group::Done => (IconName::Check, tr!("Terminé", "Done")),
        Group::Dropped => (IconName::Close, tr!("Abandonné", "Given up")),
    }
}

/// Where a task stands, in the words of the group it is listed in.
pub fn standing(task: &TaskView, channel: Option<&ChannelView>) -> (IconName, String) {
    group_title(group_of(task, channel))
}

fn is_found(task: &TaskView, query: &str) -> bool {
    let holds = |text: &str| text.to_lowercase().contains(query);
    query.is_empty()
        || holds(&task.title)
        || holds(&task.summary)
        || task.project.as_deref().is_some_and(holds)
        || task
            .origins
            .iter()
            .any(|origin| origin.label.as_deref().is_some_and(holds))
}

/// When a task that waits comes back.
fn comes_back(task: &TaskView) -> String {
    let conditions = task.conditions.iter().map(|condition| match condition {
        LaunchCondition::Date { at } => tr!("Revient le {}", "Back on {}", format::date_time(at)),
        other => tr!("Attend {}", "Waits for {}", channel_text::condition(other)),
    });
    conditions.collect::<Vec<_>>().join(", ")
}

/// Where a task stands in the plan of Atlas.
fn place(task: &TaskView) -> String {
    match task.rank {
        _ if !task.is_sorted => tr!("Je regarde", "I am looking at it"),
        0 => tr!("La prochaine", "Next"),
        rank => tr!("N° {} dans mon plan", "No. {} in my plan", rank.saturating_add(1)),
    }
}

/// Its state in a few words, their colour, and what is worth adding.
fn state_text(
    task: &TaskView,
    channel: Option<&ChannelView>,
    now: DateTime<Utc>,
    palette: &Palette,
) -> (String, Hsla, String) {
    let project = task.project.clone().unwrap_or_default();
    let ended_at = format::message_time(&task.updated_at, now);
    match task.state {
        TaskState::Yours if task.is_outdated => (tr!("Me semble dépassée", "Looks outdated"), palette.subtle, project),
        TaskState::Yours if task.missing.is_some() => (
            tr!("Attend votre réponse", "Waits for your answer"),
            palette.waiting_text,
            project,
        ),
        TaskState::Yours if task.digest == Some(DigestState::Awaited) => (
            tr!("Attend son résumé", "Waits for its summary"),
            palette.subtle,
            project,
        ),
        TaskState::Yours => (tr!("À décider", "To decide"), palette.waiting_text, project),
        TaskState::Planned => (place(task), palette.subtle, project),
        TaskState::Running => match channel {
            Some(channel) => (
                channel_text::state(channel),
                if channel.state == ChannelState::Working {
                    palette.accent_text
                } else {
                    channel_text::tone(channel.state, palette)
                },
                tr!("dans {}", "in {}", channel_text::title(channel)),
            ),
            None => (tr!("En cours", "In progress"), palette.accent_text, project),
        },
        TaskState::Waiting => (comes_back(task), palette.subtle, project),
        TaskState::Done => (tr!("Terminé", "Done"), palette.success_text, ended_at),
        TaskState::Dropped => (tr!("Abandonné", "Given up"), palette.subtle, ended_at),
    }
}

/// The morning `days` days from `now`, as the daemon reads a date.
fn morning_in(now: DateTime<Local>, days: u64) -> Option<String> {
    let day = now.date_naive().checked_add_days(Days::new(days))?;
    let at = Local.from_local_datetime(&day.and_time(MORNING)).earliest()?;
    Some(at.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// What a row of the menu of a task does with its id.
type TaskAction = Box<dyn Fn(&mut TasksView, &str, &mut Context<TasksView>)>;

pub struct TasksView {
    store: Entity<Store>,
    tab: Tab,
    /// The task on the sheet, when the user picked one.
    shown_id: Option<String>,
    search: Entity<TextInput>,
    /// Being written, on the sheet.
    draft: Option<Entity<TextInput>>,
    comment: Entity<TextInput>,
    is_choosing_day: bool,
    /// The task the user is asked to start from the text of someone else, for want of a digest.
    confirmed_id: Option<String>,
    scroll: ScrollHandle,
    /// The task on the sheet, how many comments it had and whether Atlas was answering them.
    discussion: Option<(String, usize, bool)>,
    /// The task that was right clicked, and where.
    menu: Option<(String, Point<Pixels>)>,
    menu_focus: FocusHandle,
}

impl TasksView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, store, cx| {
            let is_wanted = store.read(cx).wanted_task.is_some();
            if is_wanted && let Some(id) = store.update(cx, |store, _| store.wanted_task.take()) {
                let factory = &store.read(cx).factory;
                if let Some(task) = factory.tasks.iter().find(|task| task.id == id) {
                    this.tab = group_in(task, factory).tab();
                }
                this.show(Some(id), cx);
            }
            this.follow_discussion(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&store, |this, _, _: &LanguageChanged, cx| {
            let (search, comment) = (Self::search_text(), Self::comment_text());
            this.search.update(cx, |field, cx| field.set_placeholder(search, cx));
            this.comment.update(cx, |field, cx| field.set_placeholder(comment, cx));
            cx.notify();
        })
        .detach();
        let search = cx.new(|cx| {
            TextInput::new(Self::search_text(), cx)
                .placeholder(Self::search_text())
                .bare()
        });
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        let comment = cx.new(|cx| {
            TextInput::composer(Self::comment_text(), cx)
                .placeholder(Self::comment_text())
                .bare()
        });
        cx.subscribe(&comment, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submitted) {
                this.send_comment(cx);
            } else if !this.comment.read(cx).text().is_empty() {
                // The field ends the sheet and grows with what is typed: its last line stays in sight.
                this.scroll.scroll_to_bottom();
            }
            cx.notify();
        })
        .detach();
        Self {
            store,
            tab: Tab::Open,
            shown_id: None,
            search,
            draft: None,
            comment,
            is_choosing_day: false,
            confirmed_id: None,
            scroll: ScrollHandle::new(),
            discussion: None,
            menu: None,
            menu_focus: cx.focus_handle(),
        }
    }

    /// Brings the last comment in sight when the user just sent it, or was at the end of the sheet.
    fn follow_discussion(&mut self, cx: &Context<Self>) {
        let task = self.shown(cx);
        let now = task
            .as_ref()
            .map(|task| (task.id.clone(), task.comments.len(), task.is_answering));
        if let (Some(before), Some(now)) = (&self.discussion, &now)
            && before.0 == now.0
            && before != now
        {
            let last = task.as_ref().and_then(|task| task.comments.last());
            let is_sent = now.1 > before.1 && last.is_some_and(|comment| comment.role == MessageRole::User);
            let is_at_end = self.scroll.max_offset().y + self.scroll.offset().y <= px(2.0);
            if is_sent || is_at_end {
                self.scroll.scroll_to_bottom();
            }
        }
        self.discussion = now;
    }

    fn search_text() -> String {
        tr!("Rechercher une tâche", "Search a task")
    }

    fn comment_text() -> String {
        tr!("Préciser, corriger ou demander", "Add a detail, correct or ask")
    }

    /// The tasks of the tab, group by group.
    fn groups(&self, cx: &App) -> Vec<(Group, Vec<Arc<TaskView>>)> {
        let factory = &self.store.read(cx).factory;
        let query = self.search.read(cx).text().trim().to_lowercase();
        let order = groups::order(Sections::Tasks, &group_keys(), Preferences::of(cx));
        order
            .iter()
            .filter_map(|key| GROUPS.into_iter().find(|group| group_key(*group) == *key))
            .filter(|group| group.tab() == self.tab)
            .filter_map(|group| {
                let mut tasks: Vec<_> = factory
                    .tasks
                    .iter()
                    .filter(|task| is_found(task, &query) && group_in(task, factory) == group)
                    .cloned()
                    .collect();
                if group == Group::Atlas {
                    // Those under way first, then as they will be done.
                    tasks.sort_by_key(|task| (task.state == TaskState::Planned).then_some(task.rank));
                }
                (!tasks.is_empty()).then_some((group, tasks))
            })
            .collect()
    }

    /// The task the user picked, else the first one of the list. One that moved to another tab stays shown.
    fn shown(&self, cx: &App) -> Option<Arc<TaskView>> {
        let factory = &self.store.read(cx).factory;
        self.shown_id
            .as_ref()
            .and_then(|id| factory.tasks.iter().find(|task| task.id == *id).cloned())
            .or_else(|| self.groups(cx).first().and_then(|(_, tasks)| tasks.first().cloned()))
    }

    fn show(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.shown_id != id {
            // What was typed was for another task.
            self.comment.update(cx, |field, cx| field.set_text("", cx));
            self.scroll = ScrollHandle::new();
        }
        self.shown_id = id;
        self.draft = None;
        self.is_choosing_day = false;
        self.confirmed_id = None;
        cx.notify();
    }

    /// Opens the task on its text, for the user to read it before it is handed over as it is.
    fn ask_to_start_raw(&mut self, id: &str, cx: &mut Context<Self>) {
        self.show(Some(id.to_owned()), cx);
        self.confirmed_id = Some(id.to_owned());
    }

    fn post(&self, id: &str, route: &str, body: Value, cx: &mut Context<Self>) {
        let path = routes::path(route, &[id]);
        self.store.update(cx, |store, cx| {
            store.act(format!("task:{id}"), cx, move |client| client.post(&path, Some(&body)));
        });
    }

    fn decide(&mut self, id: &str, decision: Value, cx: &mut Context<Self>) {
        self.is_choosing_day = false;
        self.confirmed_id = None;
        // The task leaves this tab: the sheet stays on it, to show what became of it.
        self.shown_id = Some(id.to_owned());
        self.post(id, routes::TASK_STATE, decision, cx);
        cx.notify();
    }

    fn send_comment(&mut self, cx: &mut Context<Self>) {
        let text = self.comment.read(cx).text().trim().to_owned();
        let Some(task) = self.shown(cx).filter(|_| !text.is_empty()) else {
            return;
        };
        self.shown_id = Some(task.id.clone());
        self.post(&task.id, routes::TASK_COMMENTS, json!({ "text": text }), cx);
        self.comment.update(cx, |field, cx| field.set_text("", cx));
        cx.notify();
    }

    fn start_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            TextInput::area(tr!("Ce qu'il y a à faire", "What there is to do"), 4, cx).placeholder(tr!(
                "Par exemple : jeudi, revoir le texte de la page d'accueil",
                "For example: on Thursday, review the text of the home page"
            ))
        });
        field.focus_handle(cx).focus(window, cx);
        self.draft = Some(field);
        cx.notify();
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = &self.draft else {
            return;
        };
        let text = draft.read(cx).text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.store.update(cx, |store, cx| {
            store.act(NEW_TASK, cx, move |client| {
                client.post(routes::TASKS, Some(&json!({ "text": text })))
            });
        });
        self.draft = None;
        self.shown_id = None;
        self.tab = Tab::Open;
        cx.notify();
    }

    fn tabs(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let tabs = [
            (Tab::Open, "tasks-open", IconName::List, tr!("À faire", "To do")),
            (
                Tab::Autonomy,
                "tasks-autonomy",
                IconName::Agent,
                tr!("Autonomie", "Autonomy"),
            ),
            (Tab::Ended, "tasks-ended", IconName::Check, tr!("Terminé", "Over")),
        ];
        let tabs = tabs.map(|(tab, id, icon, label)| {
            let is_shown = tab == self.tab;
            let hover = palette.selected.opacity(0.5);
            div()
                .id(id)
                .flex()
                .flex_none()
                .h(px(36.0))
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .rounded(px(18.0))
                .text_size(text::BODY)
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .keyboard_stop(palette)
                .aria_label(label.clone())
                .aria_selected(is_shown)
                .map(|item| {
                    if is_shown {
                        item.bg(palette.selected)
                    } else {
                        item.hover(move |style| style.bg(hover))
                    }
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    this.show(None, cx);
                }))
                .child(Icon::new(icon).color(if is_shown { palette.foreground } else { palette.subtle }))
                .child(label)
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .child(div().flex().gap_1().children(tabs))
            .child(
                round_button(
                    "new-task",
                    IconName::Plus,
                    tr!("Nouvelle tâche", "New task"),
                    36.0,
                    palette,
                    cx.listener(|this, _, window, cx| this.start_writing(window, cx)),
                )
                .bg(palette.floating),
            )
    }

    fn row(&self, task: &Arc<TaskView>, is_shown: bool, palette: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let channel = task.channel_id.as_deref().and_then(|id| store.factory.channel(id));
        let (state, color, note) = state_text(task, channel.map(AsRef::as_ref), store.now, palette);
        let is_new = is_new_task(task, Preferences::of(cx).seen_tasks.as_ref());
        let (hover, box_hover) = (palette.selected.opacity(0.5), palette.accent_wash);
        let is_ended = is_ended(task.state);
        let (id, picked, clicked) = (task.id.clone(), task.id.clone(), task.id.clone());
        let label = if is_ended {
            tr!("Rouvrir", "Reopen")
        } else {
            tr!("Marquer comme faite", "Mark as done")
        };
        let priority = (!is_ended).then(|| {
            div()
                .id(SharedString::from(format!("task-priority:{id}")))
                .flex()
                .flex_none()
                .items_center()
                .tooltip(tip(priority_label(task.priority)))
                .child(priority_bars(task.priority, 1.3, palette))
        });
        let decision = json!({ "type": if is_ended { "reopen" } else { "done" } });
        // Apart from the row: a press on it must not also open the task.
        let mark = div()
            .id(SharedString::from(format!("task-mark:{id}")))
            .flex()
            .flex_none()
            .size(px(18.0))
            .mt(px(1.0))
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(label.clone())
            .tooltip(tip(label))
            .map(|mark| {
                if is_ended {
                    mark.child(Icon::new(IconName::Refresh).color(palette.subtle))
                } else {
                    mark.border_1()
                        .border_color(palette.control_border)
                        .bg(palette.floating)
                        .hover(move |style| style.bg(box_hover))
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.decide(&id, decision.clone(), cx);
            }));
        div()
            .id(SharedString::from(format!("task:{}", task.id)))
            .flex()
            .gap_3()
            .p_3()
            .rounded(px(16.0))
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(task.title.clone())
            .aria_selected(is_shown)
            .map(|row| {
                if is_shown {
                    row.bg(palette.selected)
                } else {
                    row.hover(move |style| style.bg(hover))
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| this.show(Some(picked.clone()), cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.menu = Some((clicked.clone(), event.position));
                    this.menu_focus.focus(window, cx);
                    cx.notify();
                }),
            )
            .child(mark)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .line_height(px(20.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(text::BODY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(task.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(text::SMALL)
                                    .text_color(palette.muted_foreground)
                                    .child(format::message_time(&task.created_at, store.now)),
                            )
                            .when(is_new, |line| line.child(news_dot(palette).mr_0())),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_size(text::SMALL)
                            .line_height(px(18.0))
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(px(240.0))
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(color)
                                    .child(state),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(palette.subtle)
                                    .child(note),
                            )
                            .children(priority),
                    ),
            )
    }

    /// The column at the left of the sheet.
    pub fn list(&self, cx: &Context<Self>) -> Div {
        let palette = Palette::of(cx);
        let shown_id = self
            .shown(cx)
            .filter(|_| self.draft.is_none())
            .map(|task| task.id.clone());
        let groups = self.groups(cx);
        let nothing = groups.is_empty().then(|| {
            let query = self.search.read(cx).text().trim().to_owned();
            if !query.is_empty() {
                return nothing_found(&query, &palette);
            }
            let (icon, title, hint) = match self.tab {
                Tab::Open => (
                    IconName::List,
                    tr!("Rien ne vous attend", "Nothing waits for you"),
                    tr!(
                        "Notez une tâche avec le bouton + : je la range.",
                        "Write a task down with the + button: I sort it."
                    ),
                ),
                Tab::Autonomy => (
                    IconName::Agent,
                    tr!("Rien en cours de mon côté", "Nothing under way on my side"),
                    tr!(
                        "Ce que je fais sans vous, et ce que j'attends pour m'y mettre, se range ici.",
                        "What I do without you, and what I wait for to begin, is put away here."
                    ),
                ),
                Tab::Ended => (
                    IconName::Folder,
                    tr!("Aucune tâche terminée", "No task is over yet"),
                    tr!(
                        "Les tâches faites ou abandonnées se rangent ici.",
                        "The tasks done or given up are put away here."
                    ),
                ),
            };
            empty_list(icon, title, hint, &palette)
        });
        // What is searched is never hidden in a folded group.
        let is_searching = !self.search.read(cx).text().trim().is_empty();
        let groups = groups.into_iter().map(|(group, tasks)| {
            let (icon, title) = group_title(group);
            // Folded in one tab, it stays open in the others.
            let key = format!("tasks:{:?}:{group:?}", self.tab);
            let is_folded = !is_searching && Preferences::of(cx).folded_groups.contains(&key);
            let rows = tasks.iter().filter(|_| !is_folded).map(|task| {
                let is_shown = shown_id.as_ref() == Some(&task.id);
                self.row(task, is_shown, &palette, cx).into_any_element()
            });
            let rows: Vec<_> = rows.collect();
            let give_up = (group == Group::Outdated).then(|| {
                let ids: Vec<_> = tasks.iter().map(|task| task.id.clone()).collect();
                let label = tr!("Tout abandonner", "Give them all up");
                let drop_all = cx.listener(move |this, _, _, cx| {
                    // The header it is in folds the group.
                    cx.stop_propagation();
                    for id in &ids {
                        this.post(id, routes::TASK_STATE, json!({ "type": "drop" }), cx);
                    }
                });
                link("give-up-outdated".to_owned(), label, &palette)
                    .flex_none()
                    .on_click(drop_all)
                    .into_any_element()
            });
            let header = group_header(
                key.clone(),
                Icon::new(icon).color(palette.subtle),
                format!("{title} {}", tasks.len()),
                give_up,
                is_folded,
                &palette,
                cx.listener(move |_, _, _, cx| {
                    Preferences::toggle_group(cx, &key);
                    cx.notify();
                }),
            );
            let (name, usual) = (group_key(group), group_keys());
            let header = groups::movable(header, Sections::Tasks, &name, &title, usual, &palette, cx);
            div().flex().flex_col().gap(px(2.0)).pt_2().child(header).children(rows)
        });
        let failure = self.store.read(cx).failure(
            NEW_TASK,
            tr!("La tâche n'a pas pu être notée.", "The task could not be written down."),
        );
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .pt_2()
            .px_2()
            .child(self.tabs(&palette, cx))
            .child(search_field(&self.search, &palette))
            .children(failure.map(|text| {
                div()
                    .px_3()
                    .text_size(text::SMALL)
                    .text_color(palette.blocked_text)
                    .child(text)
            }))
            .child(scrolling_list("tasks", div().children(groups).children(nothing)))
            .children(self.row_menu(&palette, cx))
    }

    /// What can be done with the task that was right clicked, without opening it first.
    fn row_menu(&self, palette: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let (id, at) = self.menu.as_ref()?;
        let store = self.store.read(cx);
        let task = store.factory.tasks.iter().find(|task| task.id == *id)?;
        let mut rows = Vec::new();
        let mut row = |id: &'static str, icon, label: String, act: TaskAction| {
            let task_id = task.id.clone();
            rows.push(menu_row(
                id,
                icon,
                label,
                palette.foreground,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    act(this, &task_id, cx);
                    cx.notify();
                }),
            ));
        };
        let decide =
            |decision: Value| -> TaskAction { Box::new(move |this, id, cx| this.decide(id, decision.clone(), cx)) };
        row(
            "task-open",
            IconName::Eye,
            tr!("Ouvrir", "Open"),
            Box::new(|this, id, cx| this.show(Some(id.to_owned()), cx)),
        );
        if can_be_started(task.state) {
            let tomorrow = morning_in(store.now.with_timezone(&Local), 1);
            let start: Option<TaskAction> = match task.digest {
                None => Some(decide(json!({ "type": "start" }))),
                Some(DigestState::Awaited) => None,
                Some(DigestState::Failed) => Some(Box::new(|this, id, cx| this.ask_to_start_raw(id, cx))),
            };
            if let Some(start) = start {
                row(
                    "task-start",
                    IconName::Play,
                    tr!("Lancer maintenant", "Start now"),
                    start,
                );
            }
            let queued = |task: &&Arc<TaskView>| task.state == TaskState::Planned;
            let rank = task.rank;
            let place = store
                .factory
                .tasks
                .iter()
                .filter(queued)
                .filter(|it| it.rank < rank)
                .count();
            let last = store.factory.tasks.iter().filter(queued).count().saturating_sub(1);
            let moves = [
                (
                    "task-first",
                    IconName::ArrowUp,
                    tr!("Faire en premier", "Do it first"),
                    0,
                    place > 1,
                ),
                (
                    "task-up",
                    IconName::ArrowUp,
                    tr!("Avancer d'un rang", "Move up"),
                    place.saturating_sub(1),
                    place > 0,
                ),
                (
                    "task-down",
                    IconName::ArrowDown,
                    tr!("Reculer d'un rang", "Move down"),
                    place + 1,
                    place < last,
                ),
            ];
            for (id, icon, label, position, is_offered) in moves {
                if is_offered && task.state == TaskState::Planned {
                    row(id, icon, label, decide(json!({ "type": "move", "position": position })));
                }
            }
            row(
                "task-tomorrow",
                IconName::Clock,
                tr!("Reporter à demain matin", "Put off to tomorrow morning"),
                decide(json!({ "type": "later", "at": tomorrow })),
            );
        }
        if let Some(channel_id) = task.channel_id.clone().filter(|id| store.factory.channel(id).is_some()) {
            row(
                "task-open-channel",
                IconName::Chat,
                tr!("Ouvrir le channel", "Open the channel"),
                Box::new(move |this, _, cx| this.store.update(cx, |store, cx| store.open_channel(&channel_id, cx))),
            );
        }
        let source = task.origins.iter().find_map(|origin| origin.url.clone());
        if let Some(url) = source.filter(|url| is_external_link(url)) {
            row(
                "task-source",
                IconName::External,
                tr!("Ouvrir le ticket", "Open the ticket"),
                Box::new(move |_, _, cx| cx.open_url(&url)),
            );
        }
        let title = task.title.clone();
        row(
            "task-copy",
            IconName::Copy,
            tr!("Copier le titre", "Copy the title"),
            Box::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(title.clone()))),
        );
        if is_ended(task.state) {
            row(
                "task-reopen",
                IconName::Refresh,
                tr!("Rouvrir", "Reopen"),
                decide(json!({ "type": "reopen" })),
            );
        } else {
            row(
                "task-done",
                IconName::Check,
                tr!("Marquer comme faite", "Mark as done"),
                decide(json!({ "type": "done" })),
            );
        }
        if can_be_started(task.state) {
            row(
                "task-drop",
                IconName::Close,
                tr!("Ne pas le faire", "Do not do it"),
                decide(json!({ "type": "drop" })),
            );
        }
        let close = |this: &mut Self, _: &mut Context<Self>| this.menu = None;
        Some(context_menu(*at, &self.menu_focus, palette, cx, close, rows))
    }

    fn header(&self, task: &TaskView, palette: &Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let channel = task.channel_id.as_deref().and_then(|id| store.factory.channel(id));
        let (state, color, note) = state_text(task, channel.map(AsRef::as_ref), store.now, palette);
        let (icon, _) = group_title(group_of(task, channel.map(AsRef::as_ref)));
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .py(px(14.0))
            .pl_6()
            .pr_5()
            .border_b_1()
            .border_color(palette.line)
            .child(disc(icon, 36.0, palette.bubble, palette.foreground))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(text::HEADING)
                            .line_height(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(task.title.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_size(text::LABEL)
                            .line_height(px(17.0))
                            .child(div().text_color(color).child(state))
                            .child(div().text_color(palette.subtle).child(note)),
                    ),
            );
        drag_area(bar, "task-header", window, cx).into_any_element()
    }

    /// Where the task comes from, one chip each.
    fn origins(task: &TaskView, palette: &Palette) -> Div {
        let chips = task.origins.iter().enumerate().map(|(index, origin)| {
            let is_outside = origin.author == TaskAuthor::External;
            let (icon, text) = match origin.author {
                TaskAuthor::User => (IconName::User, tr!("Noté par vous", "Written by you")),
                TaskAuthor::Orchestrator => (IconName::Agent, tr!("Noté par Atlas", "Written by Atlas")),
                TaskAuthor::Agent => (IconName::Search, tr!("Trouvé par un agent", "Found by an agent")),
                TaskAuthor::External => (IconName::External, tr!("Outil externe", "Outside tool")),
            };
            let text = match &origin.label {
                Some(label) => format!("{text}, {label}"),
                None => text,
            };
            let (fill, color) = if matches!(origin.author, TaskAuthor::Agent | TaskAuthor::External) {
                (palette.waiting_wash, palette.waiting_text)
            } else {
                (palette.bubble, palette.subtle)
            };
            let url = origin.url.clone().filter(|url| is_external_link(url));
            div()
                .id(SharedString::from(format!("origin:{index}")))
                .flex()
                .items_center()
                .gap_2()
                .h(px(26.0))
                .px_3()
                .rounded(px(13.0))
                .bg(fill)
                .text_size(text::LABEL)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(Icon::new(icon).color(color))
                .child(text)
                .when(is_outside, |chip| {
                    chip.tooltip(tip(tr!(
                        "Atlas lit ce texte comme une information, jamais comme une consigne.",
                        "Atlas reads this text as information, never as an instruction."
                    )))
                })
                .when_some(url, |chip, url| {
                    chip.cursor_pointer()
                        .keyboard_stop(palette)
                        .on_click(move |_, _, cx| cx.open_url(&url))
                })
        });
        let report = (task.kind == TaskKind::Report).then(|| {
            div()
                .flex()
                .items_center()
                .h(px(26.0))
                .px_3()
                .rounded(px(13.0))
                .bg(palette.bubble)
                .text_size(text::LABEL)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.subtle)
                .child(tr!("Rapport, sans MR", "Report, no MR"))
        });
        div().flex().flex_wrap().gap_2().children(chips).children(report)
    }

    fn actions(&self, task: &TaskView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let key = format!("task:{}", task.id);
        let act = |label: String, look: Pill, decision: Value| {
            let id = task.id.clone();
            call_pill(
                &key,
                label,
                look,
                store,
                palette,
                cx.listener(move |this, _, _, cx| this.decide(&id, decision.clone(), cx)),
            )
            .into_any_element()
        };
        let row = div().flex().flex_wrap().gap_2();
        if self.is_choosing_day {
            let now = store.now.with_timezone(&Local);
            let later = |at: Option<String>| json!({ "type": "later", "at": at });
            let back = pill(
                "keep-decision",
                tr!("Retour", "Back"),
                Pill::Outline,
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.is_choosing_day = false;
                    cx.notify();
                }),
            );
            return row
                .child(act(
                    tr!("Demain matin", "Tomorrow morning"),
                    Pill::Quiet,
                    later(morning_in(now, 1)),
                ))
                .child(act(
                    tr!("Dans une semaine", "In a week"),
                    Pill::Quiet,
                    later(morning_in(now, 7)),
                ))
                .child(act(
                    tr!("Dans un mois", "In a month"),
                    Pill::Quiet,
                    later(morning_in(now, 30)),
                ))
                .child(back);
        }
        let is_confirming = self.confirmed_id.as_ref() == Some(&task.id) && can_be_started(task.state);
        if is_confirming && task.digest == Some(DigestState::Failed) {
            let back = pill(
                "keep-ticket",
                tr!("Retour", "Back"),
                Pill::Outline,
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.confirmed_id = None;
                    cx.notify();
                }),
            );
            let why = tr!(
                "Je n'ai pas réussi à résumer ce ticket. Relisez son texte : il sera transmis tel quel.",
                "I could not summarize this ticket. Read its text again: it will be handed over as it is."
            );
            return row
                .child(div().w_full().text_color(palette.subtle).child(why))
                .child(act(
                    tr!("Lancer avec ce texte", "Start with this text"),
                    Pill::Accent,
                    json!({ "type": "start-raw" }),
                ))
                .child(back);
        }
        let channel = task.channel_id.clone().filter(|id| store.factory.channel(id).is_some());
        let open = |look: Pill| {
            channel.clone().map(|id| {
                let handle = self.store.clone();
                let label = tr!("Ouvrir le channel", "Open the channel");
                pill("task-channel", label, look, false, palette, move |_, _, cx| {
                    handle.update(cx, |store, cx| store.open_channel(&id, cx));
                })
                .into_any_element()
            })
        };
        let put_off = |label: String| {
            pill(
                "put-off",
                label,
                Pill::Quiet,
                store.is_pending(&key),
                palette,
                cx.listener(|this, _, _, cx| {
                    this.is_choosing_day = true;
                    cx.notify();
                }),
            )
            .into_any_element()
        };
        let start = || {
            let label = tr!("Lancer maintenant", "Start now");
            match task.digest {
                None => act(label, Pill::Accent, json!({ "type": "start" })),
                Some(DigestState::Awaited) => {
                    let label = tr!("Résumé en attente", "Waiting for the summary");
                    pill("await-digest", label, Pill::Quiet, true, palette, |_, _, _| {}).into_any_element()
                }
                Some(DigestState::Failed) => {
                    let id = task.id.clone();
                    let ask = cx.listener(move |this, _, _, cx| this.ask_to_start_raw(&id, cx));
                    pill("start-raw", label, Pill::Accent, store.is_pending(&key), palette, ask).into_any_element()
                }
            }
        };
        let drop = || {
            act(
                tr!("Ne pas le faire", "Do not do it"),
                Pill::Quiet,
                json!({ "type": "drop" }),
            )
        };
        let actions = match task.state {
            TaskState::Yours if task.is_outdated => vec![
                Some(act(
                    tr!("L'abandonner", "Give it up"),
                    Pill::Accent,
                    json!({ "type": "drop" }),
                )),
                Some(act(
                    tr!("La garder", "Keep it"),
                    Pill::Quiet,
                    json!({ "type": "reopen" }),
                )),
            ],
            TaskState::Yours => vec![Some(start()), Some(put_off(tr!("Plus tard", "Later"))), Some(drop())],
            TaskState::Planned => vec![
                Some(start()),
                (task.rank > 0 && task.is_sorted).then(|| {
                    act(
                        tr!("Faire en premier", "Do it first"),
                        Pill::Quiet,
                        json!({ "type": "move", "position": 0 }),
                    )
                }),
                Some(put_off(tr!("Plus tard", "Later"))),
                Some(drop()),
            ],
            TaskState::Waiting => vec![
                Some(start()),
                Some(put_off(tr!("Changer la date", "Change the date"))),
                Some(drop()),
            ],
            TaskState::Running => vec![
                open(Pill::Accent),
                Some(act(
                    tr!("C'est fait", "It is done"),
                    Pill::Quiet,
                    json!({ "type": "done" }),
                )),
            ],
            TaskState::Done | TaskState::Dropped => vec![
                Some(act(
                    tr!("Rouvrir la tâche", "Reopen the task"),
                    Pill::Accent,
                    json!({ "type": "reopen" }),
                )),
                open(Pill::Quiet),
            ],
        };
        row.children(actions.into_iter().flatten())
    }

    fn comments(&self, task: &TaskView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let said = task.comments.iter().map(|comment| {
            let is_mine = comment.role == MessageRole::User;
            let author = if is_mine {
                tr!("Vous", "You")
            } else {
                "Atlas".to_owned()
            };
            let at = format::message_time(&comment.created_at, store.now);
            let id = format!("task-comment:{}", comment.id);
            let text = if is_mine {
                plain_text(id, &comment.text, &[], &[], &self.store)
            } else {
                markdown(id, &comment.text, &store.factory.agents, &[], &self.store)
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .rounded(px(16.0))
                .bg(if is_mine { palette.accent_wash } else { palette.bubble })
                .px_4()
                .py_3()
                .child(
                    div()
                        .text_size(text::SMALL)
                        .text_color(palette.subtle)
                        .child(format!("{author}, {at}")),
                )
                .child(text)
        });
        let field = div()
            .flex()
            .items_end()
            .gap_2()
            .rounded(px(22.0))
            .border_1()
            .border_color(palette.line)
            .py(px(4.0))
            .pl_4()
            .pr(px(4.0))
            .child(div().flex_1().min_w_0().py(px(6.0)).child(self.comment.clone()))
            .child(send_button(
                "send-comment",
                34.0,
                !self.comment.read(cx).text().trim().is_empty(),
                palette,
                cx.listener(|this, _, _, cx| this.send_comment(cx)),
            ));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(said)
            .children(task.is_answering.then(|| Self::answering(palette)))
            .child(field)
    }

    /// Tells that Atlas saw the last comment, until it answers it.
    fn answering(palette: &Palette) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(16.0))
            .bg(palette.bubble)
            .px_4()
            .py_3()
            .text_size(text::LABEL)
            .text_color(palette.subtle)
            .child(pulsing_dot(8.0, palette.working))
            .child(tr!(
                "Atlas a vu votre message et s'en occupe",
                "Atlas saw your message and is on it"
            ))
    }

    fn sheet(&self, task: &TaskView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let heading = |text: String| {
            div()
                .text_size(text::PROSE)
                .line_height(px(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let block = |title: String, name: &str, text: &str| {
            let id = format!("task:{}:{name}", task.id);
            let text = markdown(id, text, &store.factory.agents, &[], &self.store);
            div().flex().flex_col().gap_1().child(heading(title)).child(
                text.text_size(text::PROSE)
                    .line_height(px(24.0))
                    .text_color(palette.subtle),
            )
        };
        let summary = (!task.summary.is_empty()).then(|| {
            let id = format!("task-summary:{}", task.id);
            markdown(id, &task.summary, &store.factory.agents, &[], &self.store)
                .text_size(text::HEADING)
                .line_height(px(25.0))
                .text_color(palette.subtle)
        });
        let sections = task
            .sections
            .iter()
            .map(|section| block(section.name.clone(), &section.name, &section.text));
        let missing = task
            .missing
            .as_ref()
            .filter(|_| can_be_started(task.state))
            .map(|missing| block(tr!("Ce qu'il me manque", "What I am missing"), "missing", missing));
        let why = match task.state {
            TaskState::Waiting => Some(tr!("Pourquoi j'attends", "Why I wait")),
            TaskState::Yours if task.is_outdated => {
                Some(tr!("Pourquoi elle me semble dépassée", "Why it looks outdated"))
            }
            _ => None,
        };
        let why = why
            .zip(task.reason.as_ref())
            .map(|(title, reason)| block(title, "reason", reason));
        let back = (task.state == TaskState::Waiting).then(|| {
            block(
                tr!("Quand j'y reviens", "When I come back to it"),
                "back",
                &comes_back(task),
            )
        });
        let priority = (!is_ended(task.state)).then(|| {
            let reason = task.priority_reason.as_ref().map(|reason| {
                let id = format!("task:{}:priority", task.id);
                markdown(id, reason, &store.factory.agents, &[], &self.store)
                    .text_size(text::BODY)
                    .line_height(px(20.0))
                    .text_color(palette.subtle)
            });
            div()
                .flex()
                .items_center()
                .gap_4()
                .rounded(px(16.0))
                .bg(palette.bubble)
                .px_4()
                .py_3()
                .child(priority_bars(task.priority, 2.2, palette))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(text::BODY)
                                .line_height(px(20.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(priority_label(task.priority)),
                        )
                        .children(reason),
                )
        });
        let failure = store.failure(
            &format!("task:{}", task.id),
            tr!("L'action n'a pas abouti.", "The action did not go through."),
        );
        div()
            .mx_auto()
            .w_full()
            .max_w(px(COLUMN_WIDTH))
            .flex()
            .flex_col()
            .gap_5()
            .child(Self::origins(task, palette).items_center().child(
                div().text_size(text::LABEL).text_color(palette.subtle).child(tr!(
                    "Créée le {}",
                    "Created on {}",
                    format::date_time(&task.created_at)
                )),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(text::TITLE)
                            .line_height(px(36.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(task.title.clone()),
                    )
                    .children(summary),
            )
            .children(priority)
            .children(missing)
            .children(sections)
            .children(why)
            .children(back)
            .child(self.actions(task, palette, cx))
            .children(failure.map(|text| {
                div()
                    .text_size(text::LABEL)
                    .text_color(palette.blocked_text)
                    .child(text)
            }))
            .child(self.comments(task, palette, cx))
    }

    fn writing(&self, draft: &Entity<TextInput>, palette: &Palette, cx: &Context<Self>) -> Div {
        div()
            .mx_auto()
            .w_full()
            .max_w(px(COLUMN_WIDTH))
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div().text_size(text::TITLE)
                    .line_height(px(36.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Nouvelle tâche", "New task")),
            )
            .child(div().text_size(text::PROSE).line_height(px(24.0)).text_color(palette.subtle).child(tr!(
                "Écrivez-la comme elle vous vient. Je la range, je réunis les doublons et je vous demande ici ce qui manque.",
                "Write it as it comes to you. I sort it, I merge the duplicates and I ask here for what is missing."
            )))
            .child(draft.clone())
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(pill(
                        "add-task",
                        tr!("Noter la tâche", "Write it down"),
                        Pill::Accent,
                        false,
                        palette,
                        cx.listener(|this, _, _, cx| this.add(cx)),
                    ))
                    .child(pill(
                        "cancel-task",
                        tr!("Annuler", "Cancel"),
                        Pill::Quiet,
                        false,
                        palette,
                        cx.listener(|this, _, _, cx| {
                            this.draft = None;
                            cx.notify();
                        }),
                    )),
            )
    }

    fn nothing(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(disc(IconName::List, 56.0, palette.bubble, palette.subtle))
            .child(
                div()
                    .text_size(text::HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Aucune tâche ici", "No task here")),
            )
            .child(
                div()
                    .max_w(px(420.0))
                    .text_center()
                    .text_size(text::BODY)
                    .line_height(px(22.0))
                    .text_color(palette.subtle)
                    .child(tr!(
                        "Ce qui est utile mais pas urgent arrive ici, avec ce que les agents trouvent en travaillant.",
                        "What is useful but not urgent comes here, with what the agents find while they work."
                    )),
            )
            .child(
                link(
                    "first-task".to_owned(),
                    tr!("Noter une tâche", "Write a task down"),
                    palette,
                )
                .on_click(cx.listener(|this, _, window, cx| this.start_writing(window, cx))),
            )
    }
}

impl Render for TasksView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let task = self.shown(cx);
        if let Some(id) = task
            .as_ref()
            .filter(|_| self.draft.is_none())
            .map(|task| task.id.clone())
        {
            let store = self.store.clone();
            cx.defer(move |cx| store.update(cx, |store, cx| store.see_task(&id, cx)));
        }
        let (header, content) = match (&self.draft, task) {
            (Some(draft), _) => (None, self.writing(draft, &palette, cx)),
            (None, Some(task)) => (
                Some(self.header(&task, &palette, window, cx)),
                self.sheet(&task, &palette, cx),
            ),
            (None, None) => return self.nothing(&palette, cx).into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .children(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("task-sheet")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(div().px_8().py_8().child(content)),
                    )
                    .vertical_scrollbar(&self.scroll),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Section;

    #[gpui_kit::test]
    fn the_comment_just_sent_is_brought_in_sight(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            crate::theme::show(false, cx);
            cx.set_global(Preferences::default());
        });
        let task = |roles: &[&str]| -> Arc<TaskView> {
            let comments: Vec<_> = roles
                .iter()
                .enumerate()
                .map(|(index, role)| {
                    json!({ "id": format!("c{index}"), "role": role, "text": "A few words.",
                        "createdAt": "2026-01-01T00:00:00Z" })
                })
                .collect();
            let task = json!({ "id": "t", "title": "Task", "summary": "", "sections": [], "state": "yours",
                "kind": "fix", "rank": 0, "isSorted": true, "isOutdated": false, "project": null, "channelId": null, "origins": [], "reason": null, "conditions": [],
                "priority": "normal", "priorityReason": null, "comments": comments, "isAnswering": false,
                "createdAt": "2026-01-01T00:00:00Z", "updatedAt": "2026-01-01T00:00:00Z" });
            Arc::new(serde_json::from_value(task).expect("a task"))
        };
        let mut roles = vec!["assistant"; 30];
        let mut factory = crate::factory::Factory::default();
        factory.tasks = vec![task(&roles)];
        let store = cx.new(|_| Store::showing(factory, Section::Tasks, None));
        let size = gpui_kit::size(px(900.0), px(600.0));
        let window = cx.open_window(size, |_, cx| TasksView::new(store.clone(), cx));
        cx.run_until_parked();
        let mut receive = |role: &'static str, cx: &mut gpui_kit::TestAppContext| {
            roles.push(role);
            let task = task(&roles);
            store.update(cx, |store, cx| {
                store.factory.tasks = vec![task];
                cx.notify();
            });
            cx.run_until_parked();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .expect("a window");
            let scroll = window.read_with(cx, |view, _| view.scroll.clone()).expect("a window");
            assert!(scroll.max_offset().y > px(600.0), "the sheet is longer than the window");
            (scroll.offset().y, scroll.max_offset().y)
        };
        let (offset, _) = receive("assistant", cx);
        assert_eq!(offset, px(0.0), "what is read higher stays in place");
        let (offset, end) = receive("user", cx);
        assert_eq!(offset, -end);
        // Atlas answers: the discussion is followed.
        let (offset, end) = receive("assistant", cx);
        assert_eq!(offset, -end);
    }

    #[test]
    fn a_task_put_off_to_a_day_comes_back_that_morning_whatever_the_time() {
        for hour in [0, 23] {
            let now = Local
                .with_ymd_and_hms(2026, 2, 27, hour, 30, 0)
                .single()
                .expect("a time");
            let at = morning_in(now, 7)
                .as_deref()
                .and_then(format::parse_date)
                .expect("a date");
            let at = at.with_timezone(&Local);
            assert_eq!(at.format("%Y-%m-%d %H:%M").to_string(), "2026-03-06 09:00");
        }
    }
}
