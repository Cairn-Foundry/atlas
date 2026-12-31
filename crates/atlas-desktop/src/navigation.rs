// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The left of the window: the list of the channels, open or archived, and the rows it is made of.

use std::sync::Arc;

use adret::components::text_input::{InputEvent, TextInput};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use chrono::{DateTime, TimeDelta, Utc};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable as _,
    FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, Point,
    Render, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::channel_text;
use crate::format;
use crate::model::{ChannelState, ChannelView, OnboardingStep};
use crate::preferences::Preferences;
use crate::store::{ChannelAct, LanguageChanged, Section, Store};
use crate::text_menu;
use crate::theme::{Palette, text};
use crate::ui::{
    KeyboardStop as _, context_menu, disc, dot, empty_list, menu, menu_row, nothing_found, pulsing_dot, round_button,
    scrolling, skeleton, tip,
};

/// What the sheet covers of the list, under its rounded corner.
pub const COVERED: f32 = 24.0;

/// Between two rows, so that the ground of one under the pointer does not touch the shown one.
pub const ROW_GAP: f32 = 4.0;

/// A field to search in, laid on the list.
pub fn search_field(field: &Entity<TextInput>, palette: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .h(px(40.0))
        .items_center()
        .gap_2()
        .px_4()
        .rounded(px(20.0))
        .bg(palette.floating)
        .text_color(palette.muted_foreground)
        .child(Icon::new(IconName::Search))
        .child(div().flex_1().min_w_0().child(text_menu::field(field)))
}

/// The text of such a field; the view that holds it is drawn again as it changes.
pub fn search_input<V: 'static>(label: String, cx: &mut Context<V>) -> Entity<TextInput> {
    let field = cx.new(|cx| TextInput::new(label.clone(), cx).placeholder(label).bare());
    cx.subscribe(&field, |_, _, _: &InputEvent, cx| cx.notify()).detach();
    field
}

/// What a row of the list says.
pub struct ListRow {
    pub id: SharedString,
    pub mark: AnyElement,
    /// Empty while a name is on its way: its place is shown.
    pub title: String,
    pub note: String,
    pub note_color: Hsla,
    pub is_shown: bool,
    /// Large for the first rows of a list, smaller for what hangs under them.
    pub is_large: bool,
}

/// What the place of a name on its way is read as.
pub fn naming_label() -> String {
    tr!("Nom en cours d'écriture", "Name being written")
}

pub fn list_row(
    row: ListRow,
    palette: &Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = palette.selected.opacity(0.5);
    let (padding, radius) = if row.is_large { (10.0, 16.0) } else { (8.0, 14.0) };
    let (name, title) = if row.title.is_empty() {
        let place = div().flex().h(px(20.0)).items_center();
        (naming_label(), place.child(skeleton(px(130.0), 12.0, palette)))
    } else {
        let title = div()
            .truncate()
            .text_size(text::BODY)
            .line_height(px(20.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(row.title.clone());
        (row.title, title)
    };
    div()
        .id(row.id)
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(10.0))
        .p(px(padding))
        .rounded(px(radius))
        .cursor_pointer()
        .keyboard_stop(palette)
        .aria_label(name)
        .aria_selected(row.is_shown)
        .map(|element| {
            if row.is_shown {
                element.bg(palette.selected)
            } else {
                element.hover(move |style| style.bg(hover))
            }
        })
        .on_click(on_click)
        .child(row.mark)
        .child(
            div().flex().flex_col().flex_1().min_w_0().child(title).child(
                div()
                    .truncate()
                    .text_size(text::SMALL)
                    .line_height(px(16.0))
                    .text_color(row.note_color)
                    .child(row.note),
            ),
        )
}

/// Marks a row that holds something the master did not see yet.
pub fn news_dot(palette: &Palette) -> Stateful<Div> {
    dot(9.0, palette.accent)
        .id("news")
        .mr_1()
        .tooltip(tip(tr!("Du nouveau pour vous", "Something new for you")))
}

/// The line that ties a row to the one above it.
pub fn branch(index: usize, palette: &Palette) -> Div {
    let (top, height) = if index == 0 {
        (-6.0, 32.0)
    } else {
        (-34.0 - ROW_GAP, 60.0 + ROW_GAP)
    };
    div()
        .absolute()
        .left(px(27.0))
        .top(px(top))
        .w(px(14.0))
        .h(px(height))
        .border_l(px(1.5))
        .border_b(px(1.5))
        .border_color(palette.border)
        .rounded_bl(px(8.0))
}

/// The disc of the main thread.
pub fn main_mark(side: f32, palette: &Palette) -> Div {
    disc(IconName::Agent, side, palette.primary, palette.primary_foreground)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Age {
    Week,
    Month,
    Older,
}

fn age(archived_at: Option<&str>, now: DateTime<Utc>) -> Age {
    let days = archived_at
        .and_then(format::parse_date)
        .map_or(TimeDelta::MAX, |at| now - at);
    if days < TimeDelta::days(7) {
        Age::Week
    } else if days < TimeDelta::days(31) {
        Age::Month
    } else {
        Age::Older
    }
}

/// What a row of the menu of a channel does with its id.
type ChannelAction = Box<dyn Fn(&mut Store, &str, &mut Context<Store>)>;

pub struct ChannelList {
    store: Entity<Store>,
    search: Entity<TextInput>,
    /// The channel that was right clicked, and where.
    menu: Option<(Arc<ChannelView>, Point<Pixels>)>,
    menu_focus: FocusHandle,
    /// The states the open channels are narrowed to, none for all of them.
    states: Vec<ChannelState>,
    state_search: Entity<TextInput>,
    is_filter_open: bool,
}

fn is_found(channel: &ChannelView, query: &str) -> bool {
    let holds = |text: &str| text.to_lowercase().contains(query);
    query.is_empty()
        || holds(&channel_text::title(channel))
        || [&channel.project, &channel.ticket_ref, &channel.summary]
            .into_iter()
            .flatten()
            .any(|text| holds(text))
}

impl ChannelList {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let label = tr!("Rechercher un channel", "Search a channel");
        let search = cx.new(|cx| TextInput::new(label.clone(), cx).placeholder(label).bare());
        cx.observe(&store, |list, store, cx| {
            // The two lists are searched apart: what was typed for one means nothing in the other.
            let placeholder = if store.read(cx).section == Section::Archives {
                tr!("Rechercher dans les archives", "Search the archives")
            } else {
                tr!("Rechercher un channel", "Search a channel")
            };
            list.search
                .update(cx, |search, cx| search.set_placeholder(placeholder, cx));
            cx.notify();
        })
        .detach();
        cx.subscribe(&store, |list, _, _: &LanguageChanged, cx| {
            list.state_search
                .update(cx, |search, cx| search.set_placeholder(Self::state_search_text(), cx));
            cx.notify();
        })
        .detach();
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        Self {
            store,
            search,
            menu: None,
            menu_focus: cx.focus_handle(),
            states: Vec::new(),
            state_search: search_input(Self::state_search_text(), cx),
            is_filter_open: false,
        }
    }

    fn state_search_text() -> String {
        tr!("Rechercher un statut", "Search a status")
    }

    /// Whether the filter lets a channel through.
    fn is_kept(&self, channel: &ChannelView) -> bool {
        self.states.is_empty() || self.states.contains(&channel.state)
    }

    fn state_row(&self, state: ChannelState, count: usize, palette: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let is_picked = self.states.contains(&state);
        let (name, hover) = (channel_text::state_name(state), palette.bubble);
        div()
            .id(SharedString::from(format!("state:{state:?}")))
            .flex()
            .flex_none()
            .h(px(36.0))
            .items_center()
            .gap_2()
            .px_3()
            .rounded(px(12.0))
            .text_size(text::BODY)
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(name.clone())
            .aria_selected(is_picked)
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                match this.states.iter().position(|picked| *picked == state) {
                    Some(place) => drop(this.states.remove(place)),
                    None => this.states.push(state),
                }
                cx.notify();
            }))
            .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name))
            .child(
                div()
                    .flex_1()
                    .text_size(text::LABEL)
                    .text_color(palette.subtle)
                    .child(count.to_string()),
            )
            .when(is_picked, |row| {
                row.child(Icon::new(IconName::Check).color(palette.accent_text))
            })
    }

    /// Narrows the list to the channels of some states, beside the search.
    fn state_filter(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let label = if self.states.is_empty() {
            tr!("Filtrer par statut", "Filter by status")
        } else {
            let names = self.states.iter().map(|state| channel_text::state_name(*state));
            tr!("Filtré : {}", "Filtered: {}", names.collect::<Vec<_>>().join(", "))
        };
        let button = round_button(
            "channel-filter",
            IconName::Filter,
            label,
            40.0,
            palette,
            cx.listener(|this, _, window, cx| {
                this.is_filter_open = !this.is_filter_open;
                if this.is_filter_open {
                    this.state_search.update(cx, |search, cx| search.set_text("", cx));
                    this.state_search.focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            }),
        )
        .bg(if self.states.is_empty() {
            palette.floating
        } else {
            palette.accent_wash
        });
        let popover = self.is_filter_open.then(|| {
            let channels = &self.store.read(cx).factory.channels;
            let query = self.state_search.read(cx).text().trim().to_lowercase();
            let rows = channel_text::STATES.into_iter().filter_map(|state| {
                let count = channels.iter().filter(|channel| channel.state == state).count();
                let is_offered = count > 0 || self.states.contains(&state);
                let is_found = channel_text::state_name(state).to_lowercase().contains(&query);
                (is_offered && is_found).then(|| self.state_row(state, count, palette, cx))
            });
            let rows: Vec<_> = rows.collect();
            let nothing = rows.is_empty().then(|| {
                div()
                    .px_3()
                    .py_2()
                    .text_size(text::LABEL)
                    .text_color(palette.subtle)
                    .child(tr!("Aucun statut", "No status"))
            });
            let clear = (!self.states.is_empty()).then(|| {
                menu_row(
                    "clear-states",
                    IconName::Close,
                    tr!("Tout afficher", "Show all"),
                    palette.subtle,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.states.clear();
                        this.is_filter_open = false;
                        cx.notify();
                    }),
                )
            });
            let content = div()
                .flex()
                .flex_col()
                .w(px(260.0))
                .gap_1()
                .child(search_field(&self.state_search, palette).bg(palette.bubble))
                .children(rows)
                .children(nothing)
                .children(clear);
            let close = |this: &mut Self, _: &mut Context<Self>| this.is_filter_open = false;
            menu(&self.menu_focus, palette, cx, close, [content])
        });
        div().relative().flex_none().child(button).children(popover)
    }

    /// What can be done with the channel that was right clicked, without opening it first.
    fn menu(&self, palette: &Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let (channel, at) = self.menu.as_ref()?;
        let mut rows = Vec::new();
        let mut row = |id, name, label: String, color, act: ChannelAction| {
            let channel_id = channel.id.clone();
            rows.push(menu_row(
                id,
                name,
                label,
                color,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    this.store.update(cx, |store, cx| act(store, &channel_id, cx));
                    cx.notify();
                }),
            ));
        };
        let strong = palette.foreground;
        row(
            "channel-open",
            IconName::Chat,
            tr!("Ouvrir", "Open"),
            strong,
            Box::new(Store::open_channel),
        );
        row(
            "channel-rename",
            IconName::Edit,
            tr!("Renommer", "Rename"),
            strong,
            Box::new(|store, id, cx| store.begin_in_channel(id, ChannelAct::Rename, cx)),
        );
        let name = channel_text::title(channel);
        row(
            "channel-copy",
            IconName::Copy,
            tr!("Copier le nom", "Copy the name"),
            strong,
            Box::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(name.clone()))),
        );
        if channel.archived_at.is_some() {
            row(
                "channel-reopen",
                IconName::Refresh,
                tr!("Rouvrir", "Reopen"),
                strong,
                Box::new(|store, id, cx| store.post_to_channel("reopen", routes::CHANNEL_REOPEN, id, cx)),
            );
        } else {
            row(
                "channel-archive",
                IconName::Folder,
                tr!("Archiver", "Archive"),
                strong,
                Box::new(|store, id, cx| store.post_to_channel("archive", routes::CHANNEL_ARCHIVE, id, cx)),
            );
        }
        row(
            "channel-delete",
            IconName::Trash,
            tr!("Supprimer", "Delete"),
            palette.blocked_text,
            Box::new(|store, id, cx| store.begin_in_channel(id, ChannelAct::Delete, cx)),
        );
        let close = |this: &mut Self, _: &mut Context<Self>| this.menu = None;
        Some(context_menu(*at, &self.menu_focus, palette, cx, close, rows))
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).text().trim().to_lowercase()
    }

    fn channel_row(
        &self,
        channel: &Arc<ChannelView>,
        note: String,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let store = self.store.read(cx);
        let is_archived = channel.archived_at.is_some();
        let id = channel.id.clone();
        let is_shown = store.thread.as_ref() == Some(&id);
        let is_busy = store.factory.is_busy(&Some(id.clone()));
        let is_unseen = !is_archived && store.factory.is_unseen(channel, &Preferences::of(cx).seen_waits);
        let mark = disc(
            channel_text::icon(channel),
            32.0,
            palette.floating,
            if is_archived {
                palette.muted_foreground
            } else {
                palette.foreground
            },
        );
        // Asked from the menu of the row: what refused it is told where it was asked.
        let refused = ["archive", "reopen"].iter().find_map(|verb| {
            let fallback = tr!("L'action n'a pas abouti.", "The action did not go through.");
            store.failure(&format!("{verb}:{id}"), fallback)
        });
        let (note, note_color) = match refused {
            Some(reason) => (reason, palette.blocked_text),
            None => (note, channel_text::tone(channel.state, palette)),
        };
        let row = ListRow {
            id: SharedString::from(format!("channel:{id}")),
            mark: mark.into_any_element(),
            title: if channel_text::is_being_named(channel, &store.factory) {
                String::new()
            } else {
                channel_text::title(channel)
            },
            note,
            note_color,
            is_shown,
            is_large: false,
        };
        let (handle, clicked) = (self.store.clone(), channel.clone());
        list_row(row, palette, move |_, _, cx| {
            handle.update(cx, |store, cx| store.open_channel(&id, cx));
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.menu = Some((clicked.clone(), event.position));
                this.menu_focus.focus(window, cx);
                cx.notify();
            }),
        )
        .when(is_busy, |row| row.child(pulsing_dot(8.0, palette.working)))
        .when(is_unseen, |row| row.child(news_dot(palette)))
    }

    fn open_channels(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let factory = &store.factory;
        let query = self.query(cx);
        let main_note = if factory.onboarding == OnboardingStep::Done {
            channel_text::main_note(factory)
        } else {
            tr!("Mise en route", "Getting started")
        };
        let handle = self.store.clone();
        let main = ListRow {
            id: "main-thread".into(),
            mark: main_mark(36.0, palette).into_any_element(),
            title: channel_text::main_title(),
            note: main_note,
            note_color: palette.muted_foreground,
            is_shown: store.thread.is_none(),
            is_large: true,
        };
        let main = list_row(main, palette, move |_, _, cx| {
            handle.update(cx, |store, cx| store.open_thread(None, cx));
        })
        .when(store.is_main_unread(cx), |row| row.child(news_dot(palette)));
        let hanging = |index: usize, row: AnyElement| {
            div()
                .relative()
                .flex()
                .pl(px(38.0))
                .child(branch(index, palette))
                .child(row)
        };
        let found: Vec<_> = factory
            .channels
            .iter()
            .filter(|channel| self.is_kept(channel) && is_found(channel, &query))
            .collect();
        let count = found.len();
        let rows = found.into_iter().enumerate().map(|(index, channel)| {
            let row = self.channel_row(channel, channel_text::live_state(channel, factory), palette, cx);
            hanging(index, row.into_any_element())
        });
        let is_searching = !query.is_empty() || !self.states.is_empty();
        let nothing = (is_searching && count == 0).then(|| {
            if query.is_empty() {
                div()
                    .pl(px(48.0))
                    .py_2()
                    .text_size(text::LABEL)
                    .text_color(palette.subtle)
                    .child(tr!("Aucun channel avec ce statut", "No channel with this status"))
            } else {
                nothing_found(&query, palette)
            }
        });
        let new = (!is_searching).then(|| {
            let (handle, hover) = (self.store.clone(), palette.selected.opacity(0.5));
            let label = tr!("Nouveau channel", "New channel");
            let row = div()
                .id("new-channel")
                .flex()
                .flex_1()
                .items_center()
                .gap(px(10.0))
                .p_2()
                .rounded(px(14.0))
                .cursor_pointer()
                .keyboard_stop(palette)
                .aria_label(label.clone())
                .text_color(palette.subtle)
                .hover(move |style| style.bg(hover))
                .on_click(move |_, _, cx| handle.update(cx, Store::create_channel))
                .child(disc(IconName::Plus, 32.0, palette.floating, palette.subtle))
                .child(div().text_size(text::BODY).font_weight(FontWeight::MEDIUM).child(label));
            div().flex().pl(px(38.0)).child(row)
        });
        let failure = store.failure(
            "new-channel",
            tr!("Le channel n'a pas pu être créé.", "The channel could not be created."),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .child(div().flex().child(main))
            .children(rows)
            .children(nothing)
            .children(new)
            .children(failure.map(|failure| {
                div()
                    .pl(px(48.0))
                    .text_size(text::SMALL)
                    .text_color(palette.blocked_text)
                    .child(failure)
            }))
    }

    fn archives_row(&self, palette: &Palette, cx: &App) -> Option<Stateful<Div>> {
        let count = self.store.read(cx).factory.archived_channel_count;
        let note = match count {
            0 => return None,
            1 => "1 channel".to_owned(),
            count => format!("{count} channels"),
        };
        let row = ListRow {
            id: "archives".into(),
            mark: disc(IconName::Folder, 36.0, palette.floating, palette.subtle).into_any_element(),
            title: tr!("Archivés", "Archived"),
            note,
            note_color: palette.muted_foreground,
            is_shown: false,
            is_large: true,
        };
        let handle = self.store.clone();
        Some(list_row(row, palette, move |_, _, cx| {
            handle.update(cx, |store, cx| store.show_section(Section::Archives, cx));
        }))
    }

    /// The way back to the open channels.
    fn channels_row(&self, palette: &Palette, cx: &App) -> Stateful<Div> {
        let note = match self.store.read(cx).factory.channels.len() {
            0 => channel_text::main_title(),
            1 => tr!("1 channel ouvert", "1 open channel"),
            count => tr!("{count} channels ouverts", "{count} open channels"),
        };
        let row = ListRow {
            id: "all-channels".into(),
            mark: disc(IconName::CaretLeft, 36.0, palette.floating, palette.subtle).into_any_element(),
            title: tr!("Tous les channels", "All channels"),
            note,
            note_color: palette.muted_foreground,
            is_shown: false,
            is_large: true,
        };
        let handle = self.store.clone();
        list_row(row, palette, move |_, _, cx| {
            handle.update(cx, |store, cx| store.show_section(Section::Channels, cx));
        })
    }

    fn archived_channels(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let query = self.query(cx);
        let mut groups = div().flex().flex_col().gap(px(ROW_GAP));
        let is_empty = !store
            .factory
            .archived_channels
            .iter()
            .any(|channel| is_found(channel, &query));
        if is_empty {
            return groups.child(if query.is_empty() {
                empty_list(
                    IconName::Folder,
                    tr!("Aucun channel archivé", "No archived channel"),
                    tr!(
                        "Un channel fini se range ici, avec tout ce qui s'y est dit.",
                        "A finished channel is put away here, with all that was said in it."
                    ),
                    palette,
                )
            } else {
                nothing_found(&query, palette)
            });
        }
        for wanted in [Age::Week, Age::Month, Age::Older] {
            let mut rows = store
                .factory
                .archived_channels
                .iter()
                .filter(|channel| is_found(channel, &query) && age(channel.archived_at.as_deref(), store.now) == wanted)
                .map(|channel| {
                    let at = channel
                        .archived_at
                        .as_deref()
                        .map_or_else(String::new, |at| format::message_time(at, store.now));
                    self.channel_row(channel, tr!("Archivé, {at}", "Archived, {at}"), palette, cx)
                })
                .peekable();
            if rows.peek().is_none() {
                continue;
            }
            let title = match wanted {
                Age::Week => tr!("Cette semaine", "This week"),
                Age::Month => tr!("Ce mois-ci", "This month"),
                Age::Older => tr!("Plus ancien", "Older"),
            };
            groups = groups
                .child(
                    div()
                        .px(px(10.0))
                        .pt_4()
                        .pb_1()
                        .text_size(text::SMALL)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.muted_foreground)
                        .child(title),
                )
                .children(rows.map(|row| div().flex().child(row)));
        }
        groups
    }
}

impl Render for ChannelList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let is_archives = self.store.read(cx).section == Section::Archives;
        let rows = if is_archives {
            self.archived_channels(&palette, cx)
        } else {
            self.open_channels(&palette, cx)
        };
        let archives = (!is_archives).then(|| self.archives_row(&palette, cx)).flatten();
        let back = is_archives.then(|| self.channels_row(&palette, cx));
        // Each list keeps its own scroll.
        let list = if is_archives { "archived-channels" } else { "channels" };
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_2()
            .children(back.map(|row| div().flex().flex_none().child(row)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_2()
                    .child(search_field(&self.search, &palette).flex_1().min_w_0())
                    .children((!is_archives).then(|| self.state_filter(&palette, cx))),
            )
            .child(scrolling(list, div().flex_1().min_h_0()).child(rows))
            .children(archives.map(|row| div().flex().flex_none().child(row)))
            .children(self.menu(&palette, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archives_are_grouped_by_their_age() {
        let now = format::parse_date("2026-02-01T00:00:00Z").expect("a date");
        assert_eq!(age(Some("2026-01-30T00:00:00Z"), now), Age::Week);
        assert_eq!(age(Some("2026-01-10T00:00:00Z"), now), Age::Month);
        assert_eq!(age(Some("2025-10-10T00:00:00Z"), now), Age::Older);
        assert_eq!(age(None, now), Age::Older);
    }
}
