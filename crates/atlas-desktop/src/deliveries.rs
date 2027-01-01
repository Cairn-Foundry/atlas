// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The deliveries: the merge requests of the agents, the safest first, and what to read before merging one.

mod discussion;
mod evidence;
mod hunks;
pub mod labels;
mod patch;
mod picture;
mod pipeline;
mod report;
mod review;
mod selection;
mod threads;
mod tree;
mod triage;
mod verdict;

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use adret::components::text_input::{InputEvent, TextInput};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use self::discussion::{Discussion, Resizing};
use self::labels::{LEVELS, by_author, is_approved, is_mergeable, kind_label, risk_bars, risk_label, subject};
use self::patch::Files;
pub use self::selection::init;
use self::threads::Reply;
use self::triage::CHOICES_HEIGHT;
use self::verdict::Writing;
use crate::channel_text;
use crate::groups::{self, Sections};
use crate::model::{AwaitingState, DeliveryDetail, DeliveryView, RiskLevel, TriageField};
use crate::navigation::search_field;
use crate::preferences::Preferences;
use crate::store::{LanguageChanged, Section, Store};
use crate::theme::{Palette, text};
use crate::ui::{
    KeyboardStop as _, Pill, bare_pill, disc, dot, empty_list, group_header, menu, menu_row, nothing_found, pill,
    round_button, scrolling_list,
};

/// The merge of several at once, apart from what is done on each.
const MERGE: &str = "merge-deliveries";
const REFRESH: &str = "refresh-deliveries";

fn delivery_ref(delivery: &DeliveryView) -> Value {
    json!({ "agentId": delivery.agent_id, "url": delivery.url, "headSha": delivery.head_sha })
}

fn call_key(delivery: &DeliveryView) -> String {
    format!("delivery:{}", delivery.url)
}

/// The group those given to the user are listed in; the others are listed by their risk.
const ASSIGNED: &str = "assigned";
/// Those a colleague answered, and those that still wait for one.
const ANSWERED: &str = "answered";
const AWAITING: &str = "awaiting";

/// The group a merge request is listed in, as its place and its fold are stored.
fn group_name(delivery: &DeliveryView) -> String {
    match delivery.awaiting {
        Some(AwaitingState::Answered) => ANSWERED.to_owned(),
        Some(AwaitingState::Waiting) => AWAITING.to_owned(),
        None if delivery.assigned.is_some() => ASSIGNED.to_owned(),
        None => format!("{:?}", delivery.risk),
    }
}

/// What a colleague did comes first, and what waits for one last.
fn group_names() -> Vec<String> {
    let by_risk = LEVELS.iter().map(|level| format!("{level:?}"));
    let first = [ANSWERED, ASSIGNED].map(str::to_owned).into_iter();
    first.chain(by_risk).chain([AWAITING.to_owned()]).collect()
}

/// What the count of the rail counts: nothing holds it back, the user is waited for.
fn ready_dot(palette: &Palette) -> Div {
    dot(9.0, palette.accent)
}

/// The last part of the path of a project, or all of it when another one ends the same way.
fn project_name<'a>(project: &'a str, projects: &BTreeSet<&str>) -> &'a str {
    let short = project.rsplit('/').next().unwrap_or(project);
    let is_shared = projects
        .iter()
        .any(|other| *other != project && other.rsplit('/').next() == Some(short));
    if is_shared { project } else { short }
}

fn projects(deliveries: &[DeliveryView]) -> BTreeSet<&str> {
    deliveries.iter().map(|delivery| delivery.project.as_str()).collect()
}

/// The projects whose path holds these words, in lower case.
fn holding<'a>(projects: &BTreeSet<&'a str>, query: &str) -> Vec<&'a str> {
    let projects = projects.iter().copied();
    projects
        .filter(|project| project.to_lowercase().contains(query))
        .collect()
}

fn heading(text: String) -> Div {
    div()
        .text_size(text::PROSE)
        .line_height(px(22.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

pub struct DeliveriesView {
    store: Entity<Store>,
    /// The merge request on the sheet, when the user picked one.
    shown_url: Option<String>,
    search: Entity<TextInput>,
    /// The only project whose merge requests are listed, none for all of them.
    project: Option<String>,
    is_project_menu_open: bool,
    project_search: Entity<TextInput>,
    file_search: Entity<TextInput>,
    /// What the user is writing about the merge request on the sheet.
    change: Option<Writing>,
    /// What the user is answering to a comment of the forge.
    reply: Option<Reply>,
    discussion: Option<Discussion>,
    /// The panel of the discussion while its edge is dragged.
    resizing: Option<Resizing>,
    /// The merge requests picked one by one, while they are.
    picked: Option<HashSet<String>>,
    /// The files folded by hand.
    folded_files: HashSet<String>,
    /// The folders folded in the tree.
    folded: HashSet<String>,
    /// The file last picked in the tree or from a finding.
    picked_file: Option<String>,
    /// The details of the report that are open.
    open_sections: HashSet<String>,
    files: Files,
    /// The merge request and the commit `files` was read for.
    read_commit: (String, Option<String>),
    scroll: ScrollHandle,
    /// Of the changed files, beside the changes.
    tree_scroll: ScrollHandle,
    is_hiding_tests: bool,
    is_merge_menu_open: bool,
    is_verdict_menu_open: bool,
    is_menu_open: bool,
    /// The merge request that was right clicked in the list, and where.
    row_menu: Option<(String, Point<Pixels>)>,
    /// The people or the labels being picked, under the title.
    triage_field: Option<TriageField>,
    /// What the merge does of the branch and of its commits, beside them.
    is_options_menu_open: bool,
    triage_search: Entity<TextInput>,
    focus: FocusHandle,
    /// Held by the changed files once some of their code is picked, to copy it.
    code_focus: FocusHandle,
}

impl DeliveriesView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, _, cx| {
            this.read_shown(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&store, |this, _, _: &LanguageChanged, cx| {
            this.search
                .update(cx, |field, cx| field.set_placeholder(Self::search_text(), cx));
            this.file_search
                .update(cx, |field, cx| field.set_placeholder(Self::file_search_text(), cx));
            this.triage_search
                .update(cx, |field, cx| field.set_placeholder(Self::triage_search_text(), cx));
            this.project_search
                .update(cx, |field, cx| field.set_placeholder(Self::project_search_text(), cx));
        })
        .detach();
        let mut field = |label: String| {
            let field = cx.new(|cx| TextInput::new(label.clone(), cx).placeholder(label).bare());
            cx.subscribe(&field, |_, _, _: &InputEvent, cx| cx.notify()).detach();
            field
        };
        let project_search = field(Self::project_search_text());
        let (search, file_search, triage_search) = (
            field(Self::search_text()),
            field(Self::file_search_text()),
            field(Self::triage_search_text()),
        );
        cx.subscribe(&project_search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submitted) {
                this.pick_first_project(cx);
            }
        })
        .detach();
        Self {
            project_search,
            search,
            file_search,
            triage_search,
            triage_field: None,
            store,
            shown_url: None,
            project: None,
            is_project_menu_open: false,
            change: None,
            reply: None,
            discussion: None,
            resizing: None,
            is_options_menu_open: false,
            picked: None,
            folded_files: HashSet::new(),
            folded: HashSet::new(),
            picked_file: None,
            open_sections: HashSet::new(),
            files: Files::default(),
            read_commit: (String::new(), None),
            scroll: ScrollHandle::new(),
            tree_scroll: ScrollHandle::new(),
            is_hiding_tests: false,
            is_merge_menu_open: false,
            is_verdict_menu_open: false,
            is_menu_open: false,
            row_menu: None,
            focus: cx.focus_handle(),
            code_focus: cx.focus_handle(),
        }
    }

    fn search_text() -> String {
        tr!("Rechercher une MR", "Search an MR")
    }

    fn file_search_text() -> String {
        tr!("Rechercher un fichier", "Search a file")
    }

    fn project_search_text() -> String {
        tr!("Rechercher un projet", "Search a project")
    }

    fn triage_search_text() -> String {
        tr!("Rechercher", "Search")
    }

    /// Asks the forges at once, instead of waiting for the next regular look.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            // Read again at once: nothing tells when they change on the forge.
            store.forget_triage();
            store.act(REFRESH, cx, |client| client.post(routes::DELIVERIES_REFRESH, None));
        });
    }

    /// What a row and the sheet are named after: the channel, else the merge request.
    fn title(&self, delivery: &DeliveryView, cx: &App) -> String {
        // The channel of a review is named after the number of the merge request.
        if delivery.assigned.is_some() {
            return subject(&delivery.title);
        }
        let factory = &self.store.read(cx).factory;
        delivery
            .channel_id
            .as_deref()
            .and_then(|id| factory.channel(id))
            .map_or_else(|| subject(&delivery.title), |channel| channel_text::title(channel))
    }

    /// The merge requests of the project the user picked, as long as it has some.
    fn in_project<'a>(&self, deliveries: &'a [DeliveryView]) -> impl Iterator<Item = &'a DeliveryView> {
        let project = self.project.clone();
        let project = project.filter(|project| deliveries.iter().any(|delivery| delivery.project == *project));
        deliveries
            .iter()
            .filter(move |delivery| project.as_ref().is_none_or(|project| delivery.project == *project))
    }

    fn pick_project(&mut self, project: Option<String>, cx: &mut Context<Self>) {
        self.is_project_menu_open = false;
        self.project = project;
        let found = self.found(cx);
        let is_listed = found
            .iter()
            .any(|delivery| Some(&delivery.url) == self.shown_url.as_ref());
        if let Some(first) = found.first().filter(|_| !is_listed) {
            self.show(first.url.clone(), cx);
        }
        cx.notify();
    }

    /// Enter in the search of the menu takes the first project it leaves.
    fn pick_first_project(&mut self, cx: &mut Context<Self>) {
        let query = self.project_search.read(cx).text().trim().to_lowercase();
        let projects = projects(&self.store.read(cx).factory.deliveries);
        let first = holding(&projects, &query).first().map(|project| (*project).to_owned());
        if first.is_some() && !query.is_empty() {
            self.pick_project(first, cx);
        }
    }

    fn found(&self, cx: &App) -> Vec<DeliveryView> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let holds = |text: &str| text.to_lowercase().contains(&query);
        let mut found: Vec<_> = self
            .in_project(&self.store.read(cx).factory.deliveries)
            .filter(|delivery| holds(&delivery.title) || holds(&delivery.project) || holds(&self.title(delivery, cx)))
            .cloned()
            .collect();
        let order = groups::order(Sections::Deliveries, &group_names(), Preferences::of(cx));
        found.sort_by_cached_key(|delivery| {
            let name = group_name(delivery);
            order.iter().position(|placed| *placed == name)
        });
        found
    }

    /// The one the user picked, else the first of the list.
    fn shown(&self, cx: &App) -> Option<DeliveryView> {
        let deliveries = &self.store.read(cx).factory.deliveries;
        self.shown_url
            .as_ref()
            .and_then(|url| deliveries.iter().find(|delivery| delivery.url == *url).cloned())
            .or_else(|| self.found(cx).into_iter().next())
    }

    fn read_shown(&mut self, cx: &mut Context<Self>) {
        if self.store.read(cx).section != Section::Deliveries {
            return;
        }
        if let Some(url) = self.store.update(cx, |store, _| store.wanted_delivery.take()) {
            // What was typed or picked must not hide the one asked for.
            self.search.update(cx, |field, cx| field.set_text("", cx));
            self.project = None;
            self.show(url, cx);
            return;
        }
        if let Some(delivery) = self.shown(cx) {
            // It stays on the sheet when another one comes before it in the list.
            self.shown_url = Some(delivery.url.clone());
            self.store.update(cx, |store, cx| {
                store.read_delivery(&delivery, cx);
                store.follow_jobs(&delivery, cx);
                store.read_triage(&delivery, cx);
                store.follow_threads(&delivery, cx);
            });
        }
    }

    /// The report and the changes of the delivery on the sheet, once they are read.
    fn detail(&self, cx: &App) -> Option<Arc<DeliveryDetail>> {
        let url = self.shown(cx)?.url;
        let read = self.store.read(cx).delivery.as_ref()?;
        let detail = read.detail.as_ref().filter(|_| read.url == url)?;
        detail.as_ref().ok().cloned()
    }

    /// Forgets the lines of another commit, then reads those of the open files.
    fn prepare(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = self.detail(cx) else { return };
        let read = self.store.read(cx).delivery.as_ref();
        let commit = read.map(|read| (read.url.clone(), read.head_sha.clone()));
        if let Some(commit) = commit.filter(|commit| *commit != self.read_commit) {
            // Another merge request may change the same file.
            if commit.0 != self.read_commit.0 {
                self.folded_files.clear();
            }
            self.read_commit = commit;
            self.files.drop_pictures(cx);
            self.files = Files::default();
        }
        self.prepare_files(&detail, cx);
    }

    fn show(&mut self, url: String, cx: &mut Context<Self>) {
        if self.shown_url.as_ref() != Some(&url) {
            self.change = None;
            self.reply = None;
            self.triage_field = None;
            self.is_options_menu_open = false;
            self.folded.clear();
            self.picked_file = None;
            self.open_sections.clear();
            self.scroll = ScrollHandle::new();
            self.tree_scroll = ScrollHandle::new();
            self.file_search.update(cx, |field, cx| field.set_text("", cx));
        }
        self.is_verdict_menu_open = false;
        self.shown_url = Some(url);
        self.read_shown(cx);
        cx.notify();
    }

    fn merge(&mut self, deliveries: &[DeliveryView], key: String, cx: &mut Context<Self>) {
        self.is_merge_menu_open = false;
        self.picked = None;
        if !deliveries.is_empty() {
            let body = json!({ "deliveries": deliveries.iter().map(delivery_ref).collect::<Vec<_>>() });
            self.store.update(cx, |store, cx| {
                store.act(key, cx, move |client| {
                    client.post(routes::DELIVERIES_MERGE, Some(&body))
                });
            });
        }
        cx.notify();
    }

    fn approve(&mut self, delivery: &DeliveryView, is_approved: bool, cx: &mut Context<Self>) {
        let mut body = delivery_ref(delivery);
        body["isApproved"] = is_approved.into();
        self.store.update(cx, |store, cx| {
            store.act(call_key(delivery), cx, move |client| {
                client.post(routes::DELIVERY_APPROVE, Some(&body))
            });
        });
    }

    /// Leaves a merge request to a colleague until they do something on it, or takes it back.
    fn await_colleague(&mut self, delivery: &DeliveryView, is_awaiting: bool, cx: &mut Context<Self>) {
        let mut body = delivery_ref(delivery);
        body["isAwaiting"] = is_awaiting.into();
        self.store.update(cx, |store, cx| {
            store.act(call_key(delivery), cx, move |client| {
                client.post(routes::DELIVERY_AWAITING, Some(&body))
            });
        });
    }

    fn review_again(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let body = delivery_ref(delivery);
        self.store.update(cx, |store, cx| {
            store.act(call_key(delivery), cx, move |client| {
                client.post(routes::DELIVERY_REVIEW, Some(&body))
            });
        });
    }

    fn resolve_conflicts(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let body = delivery_ref(delivery);
        self.store.update(cx, |store, cx| {
            store.act(call_key(delivery), cx, move |client| {
                client.post(routes::DELIVERY_RESOLVE, Some(&body))
            });
        });
    }

    fn handle_feedback(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let body = delivery_ref(delivery);
        self.store.update(cx, |store, cx| {
            store.act(call_key(delivery), cx, move |client| {
                client.post(routes::DELIVERY_FEEDBACK, Some(&body))
            });
        });
    }

    fn fix_findings(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let body = delivery_ref(delivery);
        self.store.update(cx, |store, cx| {
            store.act(call_key(delivery), cx, move |client| {
                client.post(routes::DELIVERY_FIX, Some(&body))
            });
        });
    }

    /// The button that merges several at once, and the menu that picks which.
    fn merge_bar(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let store = self.store.read(cx);
        let ready = |is_wanted: &dyn Fn(&DeliveryView) -> bool| -> Vec<DeliveryView> {
            self.in_project(&store.factory.deliveries)
                .filter(|delivery| is_mergeable(delivery) && is_wanted(delivery))
                .cloned()
                .collect()
        };
        if store.factory.deliveries.is_empty() {
            return None;
        }
        let (chosen, label) = if let Some(picked) = &self.picked {
            let chosen: Vec<_> = self
                .in_project(&store.factory.deliveries)
                .filter(|delivery| picked.contains(&delivery.url))
                .cloned()
                .collect();
            let count = chosen.len();
            let label = match count {
                0 => tr!("Cochez les MR à merger", "Tick the MRs to merge"),
                1 => tr!("Merger la MR choisie", "Merge the chosen MR"),
                _ => tr!("Merger les {count} choisies", "Merge the {count} chosen"),
            };
            (chosen, label)
        } else {
            // The work of someone else is only merged on purpose.
            let chosen = ready(&|delivery| delivery.risk == Some(RiskLevel::VeryLow) && delivery.assigned.is_none());
            let count = chosen.len();
            let label = match count {
                0 => tr!("Rien à merger sans relire", "Nothing to merge without a look"),
                1 => tr!("Merger celle à risque très faible", "Merge the very low-risk one"),
                _ => tr!(
                    "Merger les {count} à risque très faible",
                    "Merge the {count} very low-risk ones"
                ),
            };
            (chosen, label)
        };
        let is_disabled = chosen.is_empty() || store.is_pending(MERGE);
        let label = if store.is_pending(MERGE) {
            tr!("Merge en cours...", "Merging...")
        } else {
            label
        };
        let main = pill(
            "merge-all",
            label,
            Pill::Accent,
            is_disabled,
            palette,
            cx.listener(move |this, _, _, cx| this.merge(&chosen, MERGE.to_owned(), cx)),
        )
        .flex_1()
        .h(px(44.0))
        .rounded(px(22.0))
        .rounded_r(px(6.0));
        let more = if self.picked.is_some() {
            pill(
                "stop-picking",
                tr!("Annuler", "Cancel"),
                Pill::Quiet,
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.picked = None;
                    cx.notify();
                }),
            )
        } else {
            bare_pill(
                "merge-menu",
                tr!("Choisir ce qui est mergé", "Pick what is merged"),
                Pill::Accent,
                false,
                palette,
                cx.listener(|this, _, window, cx| {
                    this.is_merge_menu_open = !this.is_merge_menu_open;
                    if this.is_merge_menu_open {
                        this.focus.focus(window, cx);
                    }
                    cx.notify();
                }),
            )
            .child(Icon::new(IconName::CaretDown).color(gpui_kit::white()))
        };
        let more = more.h(px(44.0)).rounded(px(22.0)).rounded_l(px(6.0));
        let popover = self.is_merge_menu_open.then(|| {
            let approved = ready(&is_approved);
            let count = approved.len();
            let rows = [
                menu_row(
                    "merge-approved",
                    IconName::Check,
                    tr!("Celles approuvées ({count})", "The approved ones ({count})"),
                    palette.foreground,
                    palette,
                    cx.listener(move |this, _, _, cx| this.merge(&approved, MERGE.to_owned(), cx)),
                ),
                menu_row(
                    "merge-pick",
                    IconName::List,
                    tr!("Choisir une par une", "Pick them one by one"),
                    palette.foreground,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.is_merge_menu_open = false;
                        this.picked = Some(HashSet::new());
                        cx.notify();
                    }),
                ),
            ];
            let close = |this: &mut Self, _: &mut Context<Self>| this.is_merge_menu_open = false;
            menu(&self.focus, palette, cx, close, rows)
        });
        let failure = store.failure(MERGE, tr!("Le merge n'a pas abouti.", "The merge did not go through."));
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .gap(px(2.0))
                        .child(main)
                        .child(div().relative().flex_none().child(more).children(popover)),
                )
                .children(failure.map(|text| {
                    div()
                        .px_3()
                        .text_size(text::SMALL)
                        .text_color(palette.blocked_text)
                        .child(text)
                })),
        )
    }

    fn row(&self, delivery: &DeliveryView, is_shown: bool, palette: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let (icon, kind) = kind_label(delivery.kind);
        let title = self.title(delivery, cx);
        let about = match (&delivery.assigned, &delivery.blocker, delivery.reasons.first()) {
            (Some(assigned), Some(blocker), _) => format!("{}, {blocker}", by_author(assigned)),
            (Some(assigned), None, _) => {
                format!("{}, {}", by_author(assigned), risk_label(delivery.risk).to_lowercase())
            }
            (None, Some(blocker), _) => format!("{kind}, {blocker}"),
            (None, None, Some(reason)) => format!("{kind}, {reason}"),
            (None, None, None) => match subject(&delivery.title) {
                subject if subject == title => kind,
                subject => format!("{kind}, {subject}"),
            },
        };
        let is_ready = delivery.is_for_user();
        let ready = is_ready.then(|| {
            let label = if delivery.awaiting == Some(AwaitingState::Answered) {
                tr!("Retour reçu", "Answer received")
            } else if is_approved(delivery) {
                tr!("Prête à merger", "Ready to merge")
            } else {
                tr!("Prête à relire", "Ready to review")
            };
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.accent_text)
                .child(label)
        });
        let project = project_name(&delivery.project, &projects(&self.store.read(cx).factory.deliveries)).to_owned();
        let hover = palette.selected.opacity(0.5);
        let (url, picked_url, clicked_url) = (delivery.url.clone(), delivery.url.clone(), delivery.url.clone());
        let mark = match &self.picked {
            None => disc(icon, 32.0, palette.floating, palette.foreground),
            Some(picked) => {
                let is_picked = picked.contains(&delivery.url);
                disc(
                    if is_picked { IconName::Check } else { icon },
                    32.0,
                    if is_picked { palette.accent } else { palette.floating },
                    if is_picked { gpui_kit::white() } else { palette.subtle },
                )
            }
        };
        div()
            .id(SharedString::from(format!("delivery:{}", delivery.url)))
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded(px(16.0))
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(title.clone())
            .aria_selected(is_shown)
            .map(|row| {
                if is_shown {
                    row.bg(palette.selected)
                } else {
                    row.hover(move |style| style.bg(hover))
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(picked) = &mut this.picked
                    && !picked.remove(&picked_url)
                {
                    picked.insert(picked_url.clone());
                }
                this.show(url.clone(), cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.row_menu = Some((clicked_url.clone(), event.position));
                    this.focus.focus(window, cx);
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
                            .truncate()
                            .text_size(text::BODY)
                            .line_height(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SMALL)
                            .line_height(px(18.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(project),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_size(text::SMALL)
                            .line_height(px(18.0))
                            .children(ready)
                            .child(div().min_w_0().truncate().text_color(palette.subtle).child(about)),
                    ),
            )
            .when(is_approved(delivery), |row| {
                row.child(Icon::new(IconName::Check).color(palette.success_text))
            })
            .when(is_ready, |row| row.child(ready_dot(palette)))
    }

    fn refresh_button(&self, palette: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let is_pending = self.store.read(cx).is_pending(REFRESH);
        let label = if is_pending {
            tr!("Lecture des forges...", "Reading the forges...")
        } else {
            tr!("Chercher les nouvelles MR", "Look for new MRs")
        };
        round_button(
            "refresh-deliveries",
            IconName::Refresh,
            label,
            40.0,
            palette,
            cx.listener(|this, _, _, cx| this.refresh(cx)),
        )
        .bg(palette.floating)
        .when(is_pending, |button| button.opacity(0.5).cursor_default())
    }

    /// Which project is listed, once there are several to tell apart.
    fn project_filter(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let deliveries = &self.store.read(cx).factory.deliveries;
        let projects = projects(deliveries);
        if projects.len() < 2 {
            return None;
        }
        let every = tr!("Tous les projets", "Every project");
        let picked = self.project.as_deref().filter(|project| projects.contains(project));
        let label = picked.map_or_else(|| every.clone(), |project| project_name(project, &projects).to_owned());
        let button = bare_pill(
            "delivery-project",
            tr!("Projet : {label}", "Project: {label}"),
            Pill::Quiet,
            false,
            palette,
            cx.listener(|this, _, window, cx| {
                this.is_project_menu_open = !this.is_project_menu_open;
                if this.is_project_menu_open {
                    this.project_search.update(cx, |search, cx| search.set_text("", cx));
                    this.project_search.focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            }),
        )
        .w_full()
        .bg(palette.floating)
        .child(Icon::new(IconName::Folder).color(palette.subtle))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(Icon::new(IconName::CaretDown).color(palette.subtle));
        let popover = self.is_project_menu_open.then(|| {
            let choice = |project: Option<&str>, name: String| {
                let icon = if project == picked {
                    IconName::Check
                } else {
                    IconName::Folder
                };
                let project = project.map(str::to_owned);
                menu_row(
                    SharedString::from(format!("project:{}", project.as_deref().unwrap_or_default())),
                    icon,
                    name,
                    palette.foreground,
                    palette,
                    cx.listener(move |this, _, _, cx| this.pick_project(project.clone(), cx)),
                )
            };
            let query = self.project_search.read(cx).text().trim().to_lowercase();
            let found = holding(&projects, &query);
            let nothing = found.is_empty().then(|| {
                div()
                    .px_3()
                    .py_2()
                    .text_size(text::LABEL)
                    .text_color(palette.subtle)
                    .child(tr!("Aucun projet", "No project"))
            });
            let rows = found.into_iter().map(|project| {
                let count = deliveries.iter().filter(|delivery| delivery.project == project).count();
                let name = format!("{} ({count})", project_name(project, &projects));
                choice(Some(project), name)
            });
            let content = div()
                .flex()
                .flex_col()
                .w(px(300.0))
                .gap_1()
                .child(search_field(&self.project_search, palette).bg(palette.bubble))
                .child(
                    div()
                        .id("project-choices")
                        .flex()
                        .flex_col()
                        .max_h(px(CHOICES_HEIGHT))
                        .overflow_y_scroll()
                        .children(query.is_empty().then(|| choice(None, every)))
                        .children(rows)
                        .children(nothing),
                );
            let close = |this: &mut Self, _: &mut Context<Self>| this.is_project_menu_open = false;
            menu(&self.focus, palette, cx, close, [content])
        });
        Some(div().relative().flex_none().child(button).children(popover))
    }

    /// The column at the left of the sheet.
    pub fn list(&self, cx: &Context<Self>) -> Div {
        let palette = Palette::of(cx);
        let unread = self.store.read(cx).failure(
            REFRESH,
            tr!("Les forges n'ont pas pu être lues.", "The forges could not be read."),
        );
        let shown_url = self.shown(cx).map(|delivery| delivery.url);
        let found = self.found(cx);
        let nothing = found.is_empty().then(|| {
            let query = self.search.read(cx).text().trim().to_owned();
            if !query.is_empty() {
                return nothing_found(&query, &palette);
            }
            empty_list(
                IconName::Merge,
                tr!("Aucune MR à relire", "No MR to read"),
                tr!(
                    "Celles des agents et celles qu'on vous attribue arrivent ici.",
                    "Those of the agents and those you are given come here."
                ),
                &palette,
            )
        });
        // What is searched, or ticked one by one, is never hidden in a folded group.
        let is_all_open = self.picked.is_some() || !self.search.read(cx).text().trim().is_empty();
        // Already in the order of the groups, as they are found.
        let groups = found.chunk_by(|one, next| group_name(one) == group_name(next));
        let groups = groups.map(|deliveries| {
            let first = &deliveries[0];
            let name = group_name(first);
            let icon = |icon| div().child(Icon::new(icon).color(palette.subtle));
            let (label, mark) = match name.as_str() {
                ANSWERED => (tr!("Retour reçu", "Answer received"), icon(IconName::Chat)),
                AWAITING => (
                    tr!("En attente d'un retour", "Waiting for an answer"),
                    icon(IconName::Clock),
                ),
                ASSIGNED => (tr!("Attribuées à vous", "Assigned to you"), icon(IconName::Eye)),
                _ => (risk_label(first.risk), risk_bars(first.risk, &palette)),
            };
            let key = format!("deliveries:{name}");
            let is_folded = !is_all_open && Preferences::of(cx).folded_groups.contains(&key);
            let rows = deliveries.iter().filter(|_| !is_folded).map(|delivery| {
                let is_shown = shown_url.as_ref() == Some(&delivery.url);
                self.row(delivery, is_shown, &palette, cx).into_any_element()
            });
            let is_hiding_ready = is_folded && deliveries.iter().any(DeliveryView::is_for_user);
            let header = group_header(
                key.clone(),
                mark,
                format!("{label} {}", deliveries.len()),
                None,
                is_folded,
                &palette,
                cx.listener(move |_, _, _, cx| {
                    Preferences::toggle_group(cx, &key);
                    cx.notify();
                }),
            )
            .when(is_hiding_ready, |header| header.child(ready_dot(&palette)));
            let header = groups::movable(header, Sections::Deliveries, &name, &label, group_names(), &palette, cx);
            div().flex().flex_col().gap(px(2.0)).pt_2().child(header).children(rows)
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .pt_2()
            .px_2()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(search_field(&self.search, &palette).flex_1().min_w_0())
                    .child(self.refresh_button(&palette, cx)),
            )
            .children(self.project_filter(&palette, cx))
            .children(unread.map(|reason| {
                div()
                    .px_3()
                    .text_size(text::SMALL)
                    .text_color(palette.blocked_text)
                    .child(reason)
            }))
            .children(self.merge_bar(&palette, cx))
            .child(scrolling_list("deliveries", div().children(groups).children(nothing)))
            .children(self.row_menu(&palette, cx))
    }
}

impl Render for DeliveriesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let Some(delivery) = self.shown(cx) else {
            return Self::nothing(&palette).into_any_element();
        };
        self.prepare(cx);
        self.follow_reply(&delivery, cx);
        self.follow_discussion(&delivery, window, cx);
        let header = self.header(&delivery, &palette, window, cx);
        let sheet = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .id(SharedString::from(format!("delivery-sheet:{}", delivery.url)))
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(div().px_8().py_8().child(self.sheet(&delivery, &palette, cx))),
            )
            .vertical_scrollbar(&self.scroll);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(sheet)
                    .children(self.discussion_panel(&palette, window, cx))
                    .children(self.resizing_layer(window, cx)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_merge_request_in_plain_words() {
        assert_eq!(subject("feat(shop): export des factures"), "Export des factures");
        assert_eq!(subject("Un titre : avec deux points"), "Un titre : avec deux points");
        assert_eq!(subject("Not a prefix: kept"), "Not a prefix: kept");
        assert_eq!(subject(""), "");
    }

    #[test]
    fn names_a_project_by_its_last_part_unless_another_has_the_same() {
        let projects = BTreeSet::from(["team/shop", "team/api", "other/api"]);
        assert_eq!(project_name("team/shop", &projects), "shop");
        assert_eq!(project_name("team/api", &projects), "team/api");
        assert_eq!(holding(&projects, "team"), ["team/api", "team/shop"]);
        assert!(holding(&projects, "front").is_empty());
    }
}
