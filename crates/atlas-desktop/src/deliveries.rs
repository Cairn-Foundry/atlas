// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The deliveries: the merge requests of the agents, the safest first, and what to read before merging one.

use std::collections::HashSet;

use adret::components::choice::Switch;
use adret::components::text_input::{InputEvent, TextInput};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use crate::channel_text;
use crate::markdown::{is_external_link, markdown};
use crate::model::{
    AssignedView, DeliveryApproval, DeliveryDetail, DeliveryKind, DeliveryView, FileChange, ReviewProgress, RiskLevel,
};
use crate::navigation::search_field;
use crate::store::{LanguageChanged, Section, Store};
use crate::theme::{MONO_FONT, Palette, text};
use crate::ui::{KeyboardStop as _, Pill, bare_pill, call_pill, disc, drag_area, menu, menu_row, pill, round_button};

const COLUMN_WIDTH: f32 = 760.0;
/// The merge of several at once, apart from what is done on each.
const MERGE: &str = "merge-deliveries";
/// Lines the files show on their own before the next ones wait for a click.
const OPEN_LINES: u32 = 800;
/// Past that many lines a file is read on its forge.
const MAX_FILE_LINES: usize = 600;

/// The groups of the list; none for what Atlas has not read yet.
const LEVELS: [Option<RiskLevel>; 5] = [
    Some(RiskLevel::VeryLow),
    Some(RiskLevel::Low),
    Some(RiskLevel::Medium),
    Some(RiskLevel::High),
    None,
];

fn risk_label(risk: Option<RiskLevel>) -> String {
    match risk {
        Some(RiskLevel::VeryLow) => tr!("Risque très faible", "Very low risk"),
        Some(RiskLevel::Low) => tr!("Risque faible", "Low risk"),
        Some(RiskLevel::Medium) => tr!("Risque moyen", "Medium risk"),
        Some(RiskLevel::High) => tr!("Risque élevé", "High risk"),
        None => tr!("En cours de lecture", "Being read"),
    }
}

fn risk_color(risk: Option<RiskLevel>, palette: &Palette) -> Hsla {
    match risk {
        Some(RiskLevel::VeryLow | RiskLevel::Low) => palette.success_text,
        Some(RiskLevel::Medium) => palette.waiting_text,
        Some(RiskLevel::High) => palette.blocked_text,
        None => palette.subtle,
    }
}

fn kind_label(kind: DeliveryKind) -> (IconName, String) {
    match kind {
        DeliveryKind::Feature => (IconName::Plus, tr!("Fonctionnalité", "Feature")),
        DeliveryKind::Fix => (IconName::Bug, tr!("Fix", "Fix")),
        DeliveryKind::Docs => (IconName::File, tr!("Documentation", "Documentation")),
        DeliveryKind::Tests => (IconName::Check, tr!("Tests", "Tests")),
        DeliveryKind::Config => (IconName::Sliders, tr!("Configuration", "Configuration")),
        DeliveryKind::Other => (IconName::Code, tr!("Code", "Code")),
    }
}

/// The title of a merge request without what its forge asks for: `feat(shop): export, SHOP-12`.
fn subject(title: &str) -> String {
    let words = match title.split_once(": ") {
        Some((prefix, rest)) if !prefix.contains(' ') => rest,
        _ => title,
    };
    let mut letters = words.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

fn by_author(assigned: &AssignedView) -> String {
    tr!("de {}", "by {}", assigned.author)
}

fn is_approved(delivery: &DeliveryView) -> bool {
    matches!(
        delivery.approval,
        Some(DeliveryApproval::Master | DeliveryApproval::Atlas)
    )
}

fn delivery_ref(delivery: &DeliveryView) -> Value {
    json!({ "agentId": delivery.agent_id, "url": delivery.url, "headSha": delivery.head_sha })
}

fn call_key(delivery: &DeliveryView) -> String {
    format!("delivery:{}", delivery.url)
}

/// Bars as those of a signal, more of them lit as the risk grows.
fn risk_bars(risk: Option<RiskLevel>, palette: &Palette) -> Div {
    let lit = risk.map_or(0, |risk| risk as usize + 1);
    let color = risk_color(risk, palette);
    let bars = (0..4_u8).map(|index| {
        div()
            .w(px(2.5))
            .h(px(4.0 + 3.0 * f32::from(index)))
            .rounded(px(1.0))
            .bg(if usize::from(index) < lit {
                color
            } else {
                palette.selected
            })
    });
    div().flex().flex_none().items_end().gap(px(1.5)).children(bars)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Added,
    Removed,
    Same,
    /// Where the next lines are in the file.
    Place,
}

/// The lines of a patch, without the signs that open them.
fn patch_lines(patch: &str) -> impl Iterator<Item = (LineKind, String)> + '_ {
    patch.lines().filter_map(|line| {
        let kind = match line.chars().next() {
            Some('+') => LineKind::Added,
            Some('-') => LineKind::Removed,
            Some('@') => LineKind::Place,
            // "\ No newline at end of file"
            Some('\\') => return None,
            _ => LineKind::Same,
        };
        let text = match kind {
            LineKind::Place => line.rsplit("@@").next().unwrap_or_default().trim(),
            _ => line.get(1..).unwrap_or_default(),
        };
        Some((kind, text.replace('\t', "    ")))
    })
}

fn counts(added: u32, removed: u32, palette: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .gap_2()
        .text_size(text::LABEL)
        .font_weight(FontWeight::SEMIBOLD)
        .when(added > 0, |row| {
            row.child(div().text_color(palette.success_text).child(format!("+{added}")))
        })
        .when(removed > 0, |row| {
            row.child(div().text_color(palette.blocked_text).child(format!("-{removed}")))
        })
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
    /// The files folded or opened by hand, against what they do on their own.
    toggled: HashSet<String>,
    is_hiding_tests: bool,
    is_merge_menu_open: bool,
    is_menu_open: bool,
    focus: FocusHandle,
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
            store,
            shown_url: None,
            change: None,
            picked: None,
            toggled: HashSet::new(),
            is_hiding_tests: false,
            is_merge_menu_open: false,
            is_menu_open: false,
            focus: cx.focus_handle(),
        }
    }

    fn search_text() -> String {
        tr!("Rechercher une MR", "Search an MR")
    }

    fn file_search_text() -> String {
        tr!("Rechercher un fichier", "Search a file")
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
        if let Some(delivery) = self.shown(cx) {
            // It stays on the sheet when another one comes before it in the list.
            self.shown_url = Some(delivery.url.clone());
            self.store.update(cx, |store, cx| store.read_delivery(&delivery, cx));
        }
    }

    fn show(&mut self, url: String, cx: &mut Context<Self>) {
        if self.shown_url.as_ref() != Some(&url) {
            self.change = None;
            self.toggled.clear();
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

    /// The column at the left of the sheet.
    pub fn list(&self, cx: &Context<Self>) -> Div {
        let palette = Palette::of(cx);
        let shown_url = self.shown(cx).map(|delivery| delivery.url);
        let found = self.found(cx);
        let nothing = found.is_empty().then(|| {
            div()
                .px_3()
                .py_2()
                .text_size(text::LABEL)
                .text_color(palette.muted_foreground)
                .child(tr!("Aucune MR à relire", "No MR to read"))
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
            .child(search_field(&self.search, &palette))
            .children(self.merge_bar(&palette, cx))
            .child(
                div()
                    .id("deliveries")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(groups)
                    .children(nothing),
            )
    }

    fn menu(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        if is_external_link(&delivery.url) {
            let url = delivery.url.clone();
            rows.push(menu_row(
                "open-forge",
                IconName::External,
                tr!("Ouvrir sur la forge", "Open on the forge"),
                palette.foreground,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.is_menu_open = false;
                    cx.open_url(&url);
                    cx.notify();
                }),
            ));
        }
        if let Some(id) = delivery.channel_id.clone() {
            rows.push(menu_row(
                "open-channel",
                IconName::Chat,
                tr!("Ouvrir le channel", "Open the channel"),
                palette.foreground,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.is_menu_open = false;
                    this.store.update(cx, |store, cx| store.open_channel(&id, cx));
                }),
            ));
        }
        let close = |this: &mut Self, _: &mut Context<Self>| this.is_menu_open = false;
        menu(&self.focus, palette, cx, close, rows)
    }

    fn header(
        &self,
        delivery: &DeliveryView,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = self.store.read(cx);
        let key = call_key(delivery);
        let (icon, kind) = kind_label(delivery.kind);
        let change = match &delivery.assigned {
            None => Some(call_pill(
                &key,
                tr!("Demander un changement", "Ask for a change"),
                Pill::Quiet,
                store,
                palette,
                cx.listener(|this, _, window, cx| this.start_change(window, cx)),
            )),
            Some(assigned) if assigned.review == ReviewProgress::UnderWay => None,
            Some(_) => {
                let picked = delivery.clone();
                Some(call_pill(
                    &key,
                    tr!("Relire à nouveau", "Review again"),
                    Pill::Quiet,
                    store,
                    palette,
                    cx.listener(move |this, _, _, cx| this.review_again(&picked, cx)),
                ))
            }
        };
        let approved = is_approved(delivery);
        let picked = delivery.clone();
        let approve = call_pill(
            &key,
            if approved {
                tr!("Retirer l'approbation", "Take the approval back")
            } else {
                tr!("Approuver", "Approve")
            },
            Pill::Quiet,
            store,
            palette,
            cx.listener(move |this, _, _, cx| this.approve(&picked, !approved, cx)),
        );
        let picked = delivery.clone();
        // What still waits for something may be merged, but not by a habit of the hand.
        let (label, look) = if delivery.blocker.is_some() {
            (tr!("Merger quand même", "Merge anyway"), Pill::Danger)
        } else {
            (tr!("Merger", "Merge"), Pill::Accent)
        };
        let merge = call_pill(
            &key,
            label,
            look,
            store,
            palette,
            cx.listener(move |this, _, _, cx| {
                let key = call_key(&picked);
                this.merge(std::slice::from_ref(&picked), key, cx);
            }),
        );
        let more = round_button(
            "delivery-menu",
            IconName::More,
            tr!("Autres actions", "More actions"),
            36.0,
            palette,
            cx.listener(|this, _, window, cx| {
                this.is_menu_open = !this.is_menu_open;
                if this.is_menu_open {
                    this.focus.focus(window, cx);
                }
                cx.notify();
            }),
        );
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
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
                    .pl_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(text::HEADING)
                            .line_height(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title(delivery, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_size(text::LABEL)
                            .line_height(px(17.0))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(risk_color(delivery.risk, palette))
                                    .child(risk_label(delivery.risk)),
                            )
                            .child(div().min_w_0().truncate().text_color(palette.subtle).child(kind)),
                    ),
            )
            .children(change)
            .child(approve)
            .child(merge)
            .child(
                div()
                    .relative()
                    .child(more)
                    .children(self.is_menu_open.then(|| self.menu(delivery, palette, cx))),
            );
        drag_area(bar, "delivery-header", window, cx).into_any_element()
    }

    /// Why it is where it is, and what it waits for.
    fn notes(delivery: &DeliveryView, palette: &Palette) -> Div {
        let chip = |icon: IconName, text: String, fill: Hsla, color: Hsla| {
            div()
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
        };
        let waiting = |icon, text| chip(icon, text, palette.waiting_wash, palette.waiting_text);
        let approval = delivery.approval.map(|approval| match approval {
            DeliveryApproval::Master => chip(
                IconName::Check,
                tr!("Approuvée par vous, dans Atlas", "Approved by you, in Atlas"),
                palette.accent_wash,
                palette.accent_text,
            ),
            DeliveryApproval::Atlas => chip(
                IconName::Agent,
                tr!("Approuvée par Atlas", "Approved by Atlas"),
                palette.accent_wash,
                palette.accent_text,
            ),
            DeliveryApproval::Suggested => chip(
                IconName::Agent,
                tr!("Atlas l'aurait approuvée", "Atlas would have approved it"),
                palette.bubble,
                palette.subtle,
            ),
        });
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(chip(
                IconName::Folder,
                delivery.project.clone(),
                palette.bubble,
                palette.subtle,
            ))
            .children(delivery.assigned.as_ref().map(|assigned| {
                chip(
                    IconName::Eye,
                    tr!("Attribuée à vous, {}", "Assigned to you, {}", by_author(assigned)),
                    palette.bubble,
                    palette.subtle,
                )
            }))
            .children(delivery.blocker.clone().map(|text| waiting(IconName::Clock, text)))
            .children(
                delivery
                    .reasons
                    .iter()
                    .map(|reason| waiting(IconName::Warning, reason.clone())),
            )
            .children(approval)
    }

    fn change_card(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let field = self.change.as_ref()?;
        let picked = delivery.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .rounded(px(22.0))
                .bg(palette.bubble)
                .p_4()
                .child(heading(tr!("Ce qui doit changer", "What must change")))
                .child(field.clone())
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(pill(
                            "send-change",
                            tr!("Envoyer à l'agent", "Send to the agent"),
                            Pill::Accent,
                            false,
                            palette,
                            cx.listener(move |this, _, _, cx| this.send_change(&picked, cx)),
                        ))
                        .child(pill(
                            "cancel-change",
                            tr!("Annuler", "Cancel"),
                            Pill::Outline,
                            false,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.change = None;
                                cx.notify();
                            }),
                        )),
                ),
        )
    }

    fn file(&self, file: &FileChange, is_open: bool, palette: &Palette, cx: &Context<Self>) -> Div {
        let path = file.path.clone();
        let hover = palette.bubble;
        let head = div()
            .id(SharedString::from(format!("file:{path}")))
            .flex()
            .items_center()
            .gap_3()
            .h(px(44.0))
            .px_4()
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(path.clone())
            .aria_expanded(is_open)
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.toggled.remove(&path) {
                    this.toggled.insert(path.clone());
                }
                cx.notify();
            }))
            .child(
                Icon::new(if is_open {
                    IconName::CaretDown
                } else {
                    IconName::CaretRight
                })
                .color(palette.subtle),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text::LABEL)
                    .child(match &file.previous_path {
                        Some(previous) => format!("{previous} -> {}", file.path),
                        None => file.path.clone(),
                    }),
            )
            .child(counts(file.added, file.removed, palette));
        let body = is_open.then(|| {
            let note = |text: String| {
                div()
                    .px_4()
                    .py_2()
                    .text_size(text::LABEL)
                    .text_color(palette.subtle)
                    .child(text)
            };
            let body = div().border_t_1().border_color(palette.line).py_2();
            let Some(patch) = &file.patch else {
                return body.child(note(tr!(
                    "Fichier binaire, déplacé ou trop gros pour être montré ici",
                    "Binary file, moved or too large to be shown here"
                )));
            };
            let mut lines = patch_lines(patch);
            let shown: Vec<_> = lines.by_ref().take(MAX_FILE_LINES).collect();
            let rest = lines.count();
            let shown = shown.into_iter().map(|(kind, text)| {
                let (sign, fill) = match kind {
                    LineKind::Added => ("+", Some(palette.success.opacity(0.16))),
                    LineKind::Removed => ("-", Some(palette.blocked.opacity(0.14))),
                    LineKind::Same | LineKind::Place => ("", None),
                };
                div()
                    .flex()
                    .px_4()
                    .gap_3()
                    .when_some(fill, gpui_kit::Styled::bg)
                    .when(kind == LineKind::Place, |line| line.text_color(palette.subtle).py_1())
                    .child(div().flex_none().w(px(10.0)).child(sign))
                    .child(div().flex_1().min_w_0().child(match kind {
                        LineKind::Place => format!("... {text}"),
                        _ => text,
                    }))
            });
            body.child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(text::SMALL)
                    .line_height(px(22.0))
                    .children(shown),
            )
            .when(rest > 0, |body| {
                body.child(note(tr!(
                    "{rest} lignes de plus, à lire sur la forge",
                    "{rest} more lines, to read on the forge"
                )))
            })
        });
        div()
            .overflow_hidden()
            .rounded(px(18.0))
            .border_1()
            .border_color(palette.line)
            .child(head)
            .children(body)
    }

    fn changes(&self, detail: &DeliveryDetail, palette: &Palette, cx: &Context<Self>) -> Div {
        let query = self.file_search.read(cx).text().trim().to_lowercase();
        let mut open_lines = 0;
        let files: Vec<_> = detail
            .files
            .iter()
            .filter(|file| !(self.is_hiding_tests && file.is_test) && file.path.to_lowercase().contains(&query))
            .map(|file| {
                open_lines += file.added + file.removed;
                let is_open = (open_lines <= OPEN_LINES) != self.toggled.contains(&file.path);
                self.file(file, is_open, palette, cx)
            })
            .collect();
        let count = files.len();
        let added = detail.files.iter().map(|file| file.added).sum();
        let removed = detail.files.iter().map(|file| file.removed).sum();
        let view = cx.entity();
        let tests = tr!("Cacher les tests", "Hide the tests");
        let has_tests = detail.files.iter().any(|file| file.is_test);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(heading(tr!("Changements", "Changes")))
                    .child(
                        div()
                            .px_3()
                            .py_1()
                            .rounded(px(13.0))
                            .bg(palette.bubble)
                            .child(counts(added, removed, palette)),
                    )
                    .child(div().flex_1())
                    .when(has_tests, |row| {
                        row.child(div().text_size(text::LABEL).child(tests.clone())).child(
                            Switch::new("hide-tests", tests, self.is_hiding_tests)
                                .without_label()
                                .on_change(move |is_on, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.is_hiding_tests = is_on;
                                        cx.notify();
                                    });
                                }),
                        )
                    })
                    .child(
                        div()
                            .text_size(text::LABEL)
                            .text_color(palette.subtle)
                            .child(match count {
                                1 => tr!("1 fichier", "1 file"),
                                _ => tr!("{count} fichiers", "{count} files"),
                            }),
                    ),
            )
            .when(detail.files.len() > 1, |column| {
                column.child(search_field(&self.file_search, palette).bg(palette.bubble))
            })
            .children(files)
    }

    fn sheet(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let read = store
            .delivery
            .as_ref()
            .filter(|read| read.url == delivery.url)
            .and_then(|read| read.detail.as_ref());
        let said = |text: String, color| div().text_size(text::BODY).text_color(color).child(text);
        let block = |index: usize, title: &str, text: &str| {
            let id = format!("delivery-section:{}:{index}", delivery.url);
            div().flex().flex_col().gap_1().child(heading(title.to_owned())).child(
                markdown(id, text, &store.factory.agents, &[], &self.store)
                    .text_size(text::BODY)
                    .line_height(px(22.0))
                    .text_color(palette.subtle),
            )
        };
        let (sections, changes) = match read {
            Some(Ok(detail)) => (
                detail
                    .sections
                    .iter()
                    .enumerate()
                    .map(|(index, section)| block(index, &section.title, &section.text))
                    .collect(),
                self.changes(detail, palette, cx),
            ),
            Some(Err(reason)) => (Vec::new(), said(reason.clone(), palette.blocked_text)),
            None => (
                Vec::new(),
                said(
                    tr!("Lecture des changements...", "Reading the changes..."),
                    palette.subtle,
                ),
            ),
        };
        let failure = store.failure(
            &call_key(delivery),
            tr!("L'action n'a pas abouti.", "The action did not go through."),
        );
        div()
            .mx_auto()
            .w_full()
            .max_w(px(COLUMN_WIDTH))
            .flex()
            .flex_col()
            .gap_6()
            .children(failure.map(|text| said(text, palette.blocked_text)))
            .child(
                div()
                    .text_size(text::TITLE)
                    .line_height(px(36.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(subject(&delivery.title)),
            )
            .child(Self::notes(delivery, palette))
            .children(self.change_card(delivery, palette, cx))
            .children(sections)
            .child(changes)
    }

    fn nothing(palette: &Palette) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(disc(IconName::Merge, 56.0, palette.bubble, palette.subtle))
            .child(
                div().text_size(text::HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!("Rien à relire", "Nothing to read")),
            )
            .child(
                div()
                    .max_w(px(420.0))
                    .text_center().text_size(text::BODY)
                    .line_height(px(22.0))
                    .text_color(palette.subtle)
                    .child(tr!(
                        "Les MR des agents et celles qui vous sont attribuées arrivent ici, relues, avec leur niveau de risque.",
                        "The MRs of the agents and those assigned to you come here, reviewed, with their level of risk."
                    )),
            )
    }
}

impl Render for DeliveriesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let Some(delivery) = self.shown(cx) else {
            return Self::nothing(&palette).into_any_element();
        };
        let header = self.header(&delivery, &palette, window, cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .child(
                div()
                    .id(SharedString::from(format!("delivery-sheet:{}", delivery.url)))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_8()
                    .py_8()
                    .child(self.sheet(&delivery, &palette, cx)),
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
    fn reads_the_lines_of_a_patch() {
        let patch = "@@ -1,2 +1,2 @@ fn main() {\n same\n-old\n+\tnew\n\\ No newline at end of file";
        let lines: Vec<_> = patch_lines(patch).collect();
        assert_eq!(
            lines,
            [
                (LineKind::Place, "fn main() {".to_owned()),
                (LineKind::Same, "same".to_owned()),
                (LineKind::Removed, "old".to_owned()),
                (LineKind::Added, "    new".to_owned()),
            ]
        );
    }
}
