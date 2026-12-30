// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The deliveries: the merge requests of the agents, the safest first, and what to read before merging one.

mod evidence;
mod hunks;
mod labels;
mod patch;
mod pipeline;
mod report;
mod review;
mod selection;
mod tree;
mod triage;

use std::collections::HashSet;
use std::sync::Arc;

use adret::components::text_input::{InputEvent, TextInput};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use self::labels::{LEVELS, by_author, is_approved, kind_label, risk_bars, risk_label, subject};
use self::patch::Files;
pub use self::selection::init;
use crate::channel_text;
use crate::model::{DeliveryDetail, DeliveryView, RiskLevel, TriageField};
use crate::navigation::search_field;
use crate::store::{LanguageChanged, Section, Store};
use crate::theme::{Palette, text};
use crate::ui::{
    KeyboardStop as _, Pill, bare_pill, disc, empty_list, menu, menu_row, nothing_found, pill, round_button, scrolling,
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

fn heading(text: String) -> Div {
    div()
        .text_size(text::PROSE)
        .line_height(px(22.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

pub struct DeliveriesView {
    store: Entity<Store>,
    /// The merge request on the sheet, when the master picked one.
    shown_url: Option<String>,
    search: Entity<TextInput>,
    file_search: Entity<TextInput>,
    /// The change the master asks for, while he writes it.
    change: Option<Entity<TextInput>>,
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
    is_hiding_tests: bool,
    is_merge_menu_open: bool,
    is_menu_open: bool,
    /// The people or the labels being picked, under the title.
    triage_field: Option<TriageField>,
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
        })
        .detach();
        let mut field = |label: String| {
            let field = cx.new(|cx| TextInput::new(label.clone(), cx).placeholder(label).bare());
            cx.subscribe(&field, |_, _, _: &InputEvent, cx| cx.notify()).detach();
            field
        };
        Self {
            search: field(Self::search_text()),
            file_search: field(Self::file_search_text()),
            triage_search: field(Self::triage_search_text()),
            triage_field: None,
            store,
            shown_url: None,
            change: None,
            picked: None,
            folded_files: HashSet::new(),
            folded: HashSet::new(),
            picked_file: None,
            open_sections: HashSet::new(),
            files: Files::default(),
            read_commit: (String::new(), None),
            scroll: ScrollHandle::new(),
            is_hiding_tests: false,
            is_merge_menu_open: false,
            is_menu_open: false,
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

    fn triage_search_text() -> String {
        tr!("Rechercher", "Search")
    }

    /// Asks the forges at once, instead of waiting for the next regular look.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            // Read again at once: nothing tells when they change on the forge.
            store.triage = None;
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

    fn found(&self, cx: &App) -> Vec<DeliveryView> {
        let query = self.search.read(cx).text().trim().to_lowercase();
        let holds = |text: &str| text.to_lowercase().contains(&query);
        let deliveries = self.store.read(cx).factory.deliveries.iter();
        let mut found: Vec<_> = deliveries
            .filter(|delivery| holds(&delivery.title) || holds(&delivery.project) || holds(&self.title(delivery, cx)))
            .cloned()
            .collect();
        // Those given to the master come first, as in the list.
        found.sort_by_key(|delivery| delivery.assigned.is_none());
        found
    }

    /// The one the master picked, else the first of the list.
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
            // What was typed must not hide the one asked for.
            self.search.update(cx, |field, cx| field.set_text("", cx));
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
            self.read_commit = commit;
            self.files = Files::default();
        }
        self.prepare_files(&detail, cx);
    }

    fn show(&mut self, url: String, cx: &mut Context<Self>) {
        if self.shown_url.as_ref() != Some(&url) {
            self.change = None;
            self.triage_field = None;
            self.toggled.clear();
            self.folded.clear();
            self.picked_file = None;
            self.open_sections.clear();
            self.scroll = ScrollHandle::new();
            self.file_search.update(cx, |field, cx| field.set_text("", cx));
        }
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

    fn start_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            TextInput::area(tr!("Ce qui doit changer", "What must change"), 3, cx).placeholder(tr!(
                "Par exemple : le bouton doit rester visible quand la liste est vide",
                "For example: the button must stay visible when the list is empty"
            ))
        });
        field.focus_handle(cx).focus(window, cx);
        self.change = Some(field);
        cx.notify();
    }

    fn send_change(&mut self, delivery: &DeliveryView, cx: &mut Context<Self>) {
        let text = self
            .change
            .as_ref()
            // Another merge request may change the same file.
            if commit.0 != self.read_commit.0 {
                self.folded_files.clear();
            }
            .map(|field| field.read(cx).text().trim().to_owned());
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            return;
        };
        let mut body = delivery_ref(delivery);
        body["text"] = text.into();
        self.store.update(cx, |store, cx| {
            store.act(call_key(delivery), cx, move |client| {
                client.post(routes::DELIVERY_CHANGE, Some(&body))
            });
        });
        self.change = None;
        cx.notify();
    }

    /// The button that merges several at once, and the menu that picks which.
    fn merge_bar(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let store = self.store.read(cx);
        let ready = |is_wanted: &dyn Fn(&DeliveryView) -> bool| -> Vec<DeliveryView> {
            let deliveries = store.factory.deliveries.iter();
            deliveries
                .filter(|delivery| delivery.blocker.is_none() && is_wanted(delivery))
                .cloned()
                .collect()
        };
        if store.factory.deliveries.is_empty() {
            return None;
        }
        let (chosen, label) = if let Some(picked) = &self.picked {
            let deliveries = store.factory.deliveries.iter();
            let chosen: Vec<_> = deliveries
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
                    tr!(
                        "Celles approuvées dans Atlas ({count})",
                        "Those approved in Atlas ({count})"
                    ),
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
            (None, None, None) => {
                let subject = Some(subject(&delivery.title)).filter(|subject| *subject != title);
                format!("{kind}, {}", subject.unwrap_or_else(|| delivery.project.clone()))
            }
        };
        let hover = palette.selected.opacity(0.5);
        let (url, picked_url) = (delivery.url.clone(), delivery.url.clone());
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
                            .text_color(palette.subtle)
                            .child(about),
                    ),
            )
            .when(is_approved(delivery), |row| {
                row.child(Icon::new(IconName::Check).color(palette.success_text))
            })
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
        let (assigned, own): (Vec<_>, Vec<_>) = found.iter().partition(|delivery| delivery.assigned.is_some());
        let by_risk = LEVELS.into_iter().map(|level| {
            let deliveries: Vec<_> = own.iter().copied().filter(|delivery| delivery.risk == level).collect();
            (risk_label(level), risk_bars(level, &palette), deliveries)
        });
        let given = (
            tr!("Attribuées à vous", "Assigned to you"),
            div().child(Icon::new(IconName::Eye).color(palette.subtle)),
            assigned,
        );
        let groups = std::iter::once(given)
            .chain(by_risk)
            .filter_map(|(label, mark, deliveries)| {
                if deliveries.is_empty() {
                    return None;
                }
                let title = format!("{label} {}", deliveries.len());
                let rows = deliveries.into_iter().map(|delivery| {
                    let is_shown = shown_url.as_ref() == Some(&delivery.url);
                    self.row(delivery, is_shown, &palette, cx).into_any_element()
                });
                Some(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .pt_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .pb_1()
                                .text_size(text::LABEL)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.subtle)
                                .child(mark)
                                .child(title),
                        )
                        .children(rows),
                )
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
            .children(unread.map(|reason| {
                div()
                    .px_3()
                    .text_size(text::SMALL)
                    .text_color(palette.blocked_text)
                    .child(reason)
            }))
            .children(self.merge_bar(&palette, cx))
            .child(
                scrolling("deliveries", div().flex_1().min_h_0())
                    .children(groups)
                    .children(nothing),
            )
    }
}

impl Render for DeliveriesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let Some(delivery) = self.shown(cx) else {
            return Self::nothing(&palette).into_any_element();
        };
        self.prepare(cx);
        let header = self.header(&delivery, &palette, window, cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id(SharedString::from(format!("delivery-sheet:{}", delivery.url)))
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(div().px_8().py_8().child(self.sheet(&delivery, &palette, cx))),
                    )
                    .vertical_scrollbar(&self.scroll),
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
}
