// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The messages of a thread, from the first one held to what Atlas is thinking of.

mod zoom;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use adret::components::text_input::{InputEvent, TextInput};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use chrono::TimeDelta;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::TextViewState;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, EventEmitter, Focusable as _, FollowMode,
    FontWeight, HighlightStyle, InteractiveElement, IntoElement, ListAlignment, ListState, ParentElement, Pixels,
    Render, SharedString, StatefulInteractiveElement, Styled, StyledText, Subscription, Task, Window, div, list,
    prelude::FluentBuilder, px,
};

use crate::channel_text;
use crate::chat_card::{chat_card, is_plain_text};
use crate::factory::{Factory, ThreadKey};
use crate::format;
use crate::frames;
use crate::markdown::{link_channel, long_texts, markdown, plain_text};
use crate::merge_request_card::merge_request_card;
use crate::model::{
    AgentView, CardAnswerInput, ChatMessage, MessageAction, MessageKind, MessageRole, MessageSender, MessageTopic,
    OnboardingStep,
};
use crate::points::{PointCloud, SharedCloud, point_cloud};
use crate::settings::Tab;
use crate::store::{Section, Store, animation_now};
use crate::theme::{Palette, text};
use crate::thread_card::{CARD_WIDTH, CardUse, FRAME_INNER_RADIUS, answer_key, thread_card, waiting_card};
use crate::ui::{Pill, bare_pill, link, pill, round_button};
use crate::welcome::Welcome;
use zoom::Zoom;

/// The column of the messages, in the middle of the sheet.
pub const COLUMN_WIDTH: f32 = 800.0;
const ORB_SIDE: f32 = 22.0;
/// How long the light takes to go over the word that tells Atlas thinks, and away.
const SHIMMER_MS: f64 = 1800.0;
const ARRIVAL_MS: f64 = 300.0;
const COPIED_NOTICE: Duration = Duration::from_millis(1500);
/// How long a card the user was led to stays lit, and how much of it is the light going out.
const HIGHLIGHT: Duration = Duration::from_millis(3000);
const HIGHLIGHT_FADE_MS: f64 = 900.0;
const CLOCK_TICK: Duration = Duration::from_secs(1);
/// What is laid out above and under the visible part of the thread, so that a scroll shows no gap.
const OVERDRAW: Pixels = px(400.0);
/// A silence after which the time is written again.
const SILENCE: TimeDelta = TimeDelta::minutes(30);

/// The turning sphere that stands for Atlas while it thinks.
struct Orb {
    cloud: SharedCloud,
}

impl Orb {
    fn new() -> Self {
        Self {
            cloud: PointCloud::shared(),
        }
    }
}

impl Render for Orb {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let now = animation_now();
        if !cx.reduce_motion() {
            frames::request(window, cx);
        }
        point_cloud(&self.cloud, ORB_SIDE, now, palette.foreground, palette.working)
    }
}

/// The word shown while Atlas works, with a light that sweeps over it. A view of its own: the
/// thread is not drawn again at each of its frames.
struct ThinkingLabel;

/// How lit the place `at` of the word is, both from 0 to 1, at this share of the sweep.
fn shimmer(at: f32, progress: f32) -> f32 {
    (1.0 - (at - 2.0 * progress).abs() / 0.3).max(0.0)
}

impl Render for ThinkingLabel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let word = tr!("Réfléchit", "Thinking");
        let mut lights = Vec::new();
        if !cx.reduce_motion() {
            frames::request(window, cx);
            let progress = ((animation_now() / SHIMMER_MS).fract()) as f32;
            let length = word.len() as f32;
            lights.extend(word.char_indices().map(|(start, letter)| {
                let light = shimmer((start as f32 + 0.5) / length, progress);
                let color = palette
                    .muted_foreground
                    .blend(palette.foreground.opacity(light * palette.foreground.a));
                (start..start + letter.len_utf8(), HighlightStyle::color(color))
            }));
        }
        div()
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.muted_foreground)
            .child(StyledText::new(word).with_highlights(lights))
    }
}

/// The user takes back a message that waits its turn.
pub struct Withdraw(pub Arc<ChatMessage>);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Row {
    /// Offers the messages before the first one held.
    Older,
    Message(String),
    /// Stands before the first message that came since the user last read the thread.
    New,
    /// The channels that wait for the user, in the main thread.
    Waiting,
    /// The step of the welcome under way, in the main thread too.
    Welcome,
    /// Stands after the last message while Atlas thinks.
    Thinking,
}

pub struct Thread {
    store: Entity<Store>,
    key: ThreadKey,
    welcome: Entity<Welcome>,
    rows: Vec<Row>,
    list: ListState,
    /// How many messages came at the end while the user was reading higher.
    unseen: usize,
    /// When the last message read before the new ones was written. It holds for the whole visit:
    /// what is new does not stop being marked as soon as it is in sight.
    new_since: Option<String>,
    /// Whether the end of the thread was under the eyes of the user when it was last drawn.
    is_read: bool,
    _activation: Option<Subscription>,
    orb: Entity<Orb>,
    thinking_label: Entity<ThinkingLabel>,
    /// The rows that just came, and when: they slide into the thread.
    arrivals: HashMap<Row, f64>,
    /// The message or the card whose text was just copied.
    copied_id: Option<String>,
    open_files: HashSet<String>,
    cards: HashMap<String, CardUse>,
    /// The card to bring in sight, until its message is held.
    wanted_card: Option<String>,
    /// The card just brought in sight, and since when.
    highlighted: Option<(String, f64)>,
    thinking_since: Option<Instant>,
    /// The long texts of the rows, held so that a row keeps its height while it is out of sight.
    texts: RefCell<HashSet<Entity<TextViewState>>>,
    /// The cards enlarged, in the place of the messages.
    zoom: Option<Zoom>,
    /// Whether it stands in a panel, with little room at its sides.
    is_narrow: bool,
    _clock: Option<Task<()>>,
}

impl EventEmitter<Withdraw> for Thread {}

/// Whether the user wrote it himself: other conversations of Atlas write on his side too.
pub fn is_from_user(message: &ChatMessage) -> bool {
    message.role == MessageRole::User && message.sender.is_none()
}

/// The place of the first message of Atlas written after `since`.
fn first_new(messages: &[Arc<ChatMessage>], since: &str) -> Option<usize> {
    let since = format::parse_date(since)?;
    messages.iter().position(|message| {
        message.role == MessageRole::Assistant && format::parse_date(&message.created_at).is_some_and(|at| at > since)
    })
}

/// The rows of a thread. What is `live`, the welcome or what waits, comes after what was said, but before the messages of the
/// user that have no answer yet: his words and their answer stay together.
fn rows(
    messages: &[Arc<ChatMessage>],
    has_more: bool,
    new_from: Option<usize>,
    live: Option<Row>,
    is_busy: bool,
) -> Vec<Row> {
    let unanswered = messages
        .iter()
        .rev()
        .take_while(|message| message.role == MessageRole::User)
        .count();
    let (said, unanswered) = messages.split_at(messages.len() - unanswered);
    let row = |message: &Arc<ChatMessage>| Row::Message(message.id.clone());
    let mut rows: Vec<_> = has_more
        .then_some(Row::Older)
        .into_iter()
        .chain(said.iter().map(row))
        .chain(live)
        .chain(unanswered.iter().map(row))
        .chain(is_busy.then_some(Row::Thinking))
        .collect();
    if let Some(place) = new_from {
        rows.insert(place + usize::from(has_more), Row::New);
    }
    rows
}

/// What was said or begun last, which the thread scrolls to when it changes.
fn newest(rows: &[Row]) -> Option<&Row> {
    rows.iter()
        .rev()
        .find(|row| matches!(row, Row::Message(_) | Row::Thinking))
}

/// How many rows stay in place at the start and at the end of the thread.
fn kept_rows(old: &[Row], new: &[Row]) -> (usize, usize) {
    let start = old.iter().zip(new).take_while(|(old, new)| old == new).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(old, new)| old == new)
        .count();
    (start, end)
}

impl Thread {
    pub fn new(store: Entity<Store>, key: ThreadKey, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, _, cx| {
            this.follow(cx);
            cx.notify();
        })
        .detach();
        let welcome = cx.new(|cx| Welcome::new(store.clone(), cx));
        let mut thread = Self {
            store,
            key,
            welcome,
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, OVERDRAW).measure_all(),
            unseen: 0,
            new_since: None,
            is_read: false,
            _activation: None,
            orb: cx.new(|_| Orb::new()),
            thinking_label: cx.new(|_| ThinkingLabel),
            arrivals: HashMap::new(),
            copied_id: None,
            open_files: HashSet::new(),
            cards: HashMap::new(),
            wanted_card: None,
            highlighted: None,
            thinking_since: None,
            texts: RefCell::default(),
            zoom: None,
            is_narrow: false,
            _clock: None,
        };
        let weak = cx.weak_entity();
        thread.list.set_item_measurement_readiness(move |index, cx| {
            let thread = weak.upgrade();
            thread.is_none_or(|thread| thread.read(cx).has_final_height(index, cx))
        });
        thread.show_end();
        thread.follow(cx);
        thread
    }

    /// For a panel, where the margins of the sheet would eat the words.
    pub fn narrow(mut self) -> Self {
        self.is_narrow = true;
        self
    }

    /// Keeps up with what is new to the user: all that came while he did not have the end of the
    /// thread under his eyes, until he leaves it or answers.
    fn mark_new(&mut self, cx: &Context<Self>) {
        let store = self.store.read(cx);
        let is_shown = store.is_showing(&self.key);
        if !is_shown {
            self.new_since = None;
            self.is_read = false;
        }
        let Some(thread) = store.factory.thread(&self.key).filter(|thread| thread.is_loaded) else {
            return;
        };
        let last = thread.messages.last();
        let has_answered =
            last.is_some_and(|message| is_from_user(message) && !self.rows.contains(&Row::Message(message.id.clone())));
        if is_shown && !self.rows.is_empty() && has_answered {
            self.new_since = None;
            self.is_read = true;
        }
        if !self.is_read
            && let Some(read_at) = store.read_at(&self.key, cx)
            && first_new(&thread.messages, read_at).is_some()
        {
            self.new_since = Some(read_at.to_owned());
        }
    }

    /// Brings the rows up to date, and shows the last one when the end of the thread changed.
    fn follow(&mut self, cx: &mut Context<Self>) {
        self.mark_new(cx);
        let factory = &self.store.read(cx).factory;
        let is_busy = factory.is_busy(&self.key);
        let live = if self.key.is_some() {
            None
        } else if factory.onboarding != OnboardingStep::Done {
            Some(Row::Welcome)
        } else {
            factory.waiting_channels().next().map(|_| Row::Waiting)
        };
        let new = factory.thread(&self.key).map_or_else(Vec::new, |thread| {
            let since = self.new_since.as_deref();
            let new_from = since.and_then(|since| first_new(&thread.messages, since));
            rows(&thread.messages, thread.has_more, new_from, live, is_busy)
        });
        if new != self.rows {
            let (start, end) = kept_rows(&self.rows, &new);
            self.list.splice(start..self.rows.len() - end, new.len() - end - start);
            let has_new_end = newest(&self.rows) != newest(&new);
            let is_new = |row: &&Row| matches!(row, Row::Message(_)) && !self.rows.contains(row);
            let came = new[start..].iter().filter(is_new).count();
            // What the thread opens on is already there, and so are the older messages.
            if !self.rows.is_empty() && has_new_end && !cx.reduce_motion() {
                let now = animation_now();
                let arrivals: Vec<_> = new[start..].iter().filter(is_new).cloned().collect();
                self.arrivals.extend(arrivals.into_iter().map(|row| (row, now)));
            }
            self.rows = new;
            if has_new_end {
                let last = self.last_message(cx);
                let is_said = last.is_some_and(|message| is_from_user(message));
                if is_said {
                    // What they just wrote, and its answer, are in the thread.
                    self.zoom = None;
                }
                if is_said || self.is_at_end() {
                    self.show_end();
                } else {
                    self.unseen += came;
                }
            }
            self.seek_card(cx);
        }
        if is_busy && self.thinking_since.is_none() {
            self.thinking_since = Some(Instant::now());
            self._clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(CLOCK_TICK).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }));
        } else if !is_busy {
            self.thinking_since = None;
            self._clock = None;
        }
    }

    /// Whether the row that was just laid out has the height it will keep: a long text has none until
    /// it is read.
    fn has_final_height(&self, index: usize, cx: &App) -> bool {
        let Some(Row::Message(id)) = self.rows.get(index) else {
            return true;
        };
        let thread = self.store.read(cx).factory.thread(&self.key);
        let message = thread.and_then(|thread| thread.messages.iter().find(|message| message.id == *id));
        let card = message
            .and_then(|message| message.card_id.as_ref())
            .map(|card_id| format!("card:{card_id}:"));
        let (words, report) = (format!("message:{id}"), format!("report:{id}"));
        let is_of_row = |text: &str| {
            text == words || text == report || card.as_ref().is_some_and(|card| text.starts_with(card.as_str()))
        };
        let texts = long_texts(is_of_row, cx);
        let is_final = texts.iter().all(|text| !text.read(cx).is_parsing());
        self.texts.borrow_mut().extend(texts);
        is_final
    }

    fn last_message<'a>(&self, cx: &'a Context<Self>) -> Option<&'a Arc<ChatMessage>> {
        self.store.read(cx).factory.thread(&self.key)?.messages.last()
    }

    /// Whether the last message is in sight, or the thread is about to bring it there.
    fn is_at_end(&self) -> bool {
        self.list.is_following_tail() || self.list.is_scrolled_to_end() == Some(true)
    }

    /// Shows the last message, and those to come as they come.
    fn show_end(&mut self) {
        self.unseen = 0;
        self.list.set_follow_mode(FollowMode::Tail);
    }

    /// Brings a card in sight and lights it up for a moment.
    pub fn show_card(&mut self, card_id: &str, cx: &mut Context<Self>) {
        self.zoom = None;
        self.wanted_card = Some(card_id.to_owned());
        self.seek_card(cx);
        cx.notify();
    }

    /// Goes to the wanted card, reading the older messages until the one that holds it is there.
    fn seek_card(&mut self, cx: &mut Context<Self>) {
        let Some(wanted) = self.wanted_card.clone() else { return };
        let Some(thread) = self.store.read(cx).factory.thread(&self.key) else {
            return;
        };
        let holds = |message: &&Arc<ChatMessage>| message.card_id.as_ref() == Some(&wanted);
        let row = thread
            .messages
            .iter()
            .find(holds)
            .map(|message| Row::Message(message.id.clone()));
        let place = row.and_then(|row| self.rows.iter().position(|held| *held == row));
        let Some(place) = place else {
            if thread.has_more {
                // Not from inside the update of the store that brought these rows.
                let (store, key) = (self.store.clone(), self.key.clone());
                cx.defer(move |cx| store.update(cx, |store, cx| store.read_thread(key, true, cx)));
            } else {
                self.wanted_card = None;
            }
            return;
        };
        self.wanted_card = None;
        self.list.pause_following_tail();
        self.list.scroll_to_reveal_item(place);
        let since = animation_now();
        self.highlighted = Some((wanted, since));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HIGHLIGHT).await;
            let _ = this.update(cx, |this, cx| {
                // Another card shown since keeps its own light.
                if this.highlighted.as_ref().is_some_and(|(_, at)| *at == since) {
                    this.highlighted = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The light around the card just brought in sight: whole at first, then it fades away.
    fn highlight(&self, card_id: &str, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let (_, since) = self.highlighted.as_ref().filter(|(id, _)| id == card_id)?;
        let left = HIGHLIGHT.as_secs_f64() * 1000.0 - (animation_now() - since);
        let light = if cx.reduce_motion() {
            1.0
        } else {
            (left / HIGHLIGHT_FADE_MS).clamp(0.0, 1.0) as f32
        };
        Some(
            div()
                .absolute()
                .top(px(-5.0))
                .bottom(px(-5.0))
                .left(px(-5.0))
                .right(px(-5.0))
                .rounded(FRAME_INNER_RADIUS + px(6.0))
                .border(px(3.0))
                .border_color(palette.accent.opacity(0.65 * light)),
        )
    }

    /// Whether the user has the last message under his eyes. A thread that fits has no end to
    /// scroll to: nothing of it can be out of sight.
    fn is_end_read(&self) -> bool {
        self.is_at_end() || (self.list.is_scrolled_to_end().is_none() && self.unseen == 0)
    }

    /// The way back to the last message from higher in the thread, and how many came meanwhile.
    fn way_down(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let has_unseen = self.unseen > 0;
        if !has_unseen && (self.is_at_end() || self.list.is_scrolled_to_end().is_none()) {
            return None;
        }
        let label = match self.unseen {
            0 => tr!("Dernier message", "Last message"),
            1 => tr!("1 nouveau message", "1 new message"),
            count => tr!("{count} nouveaux messages", "{count} new messages"),
        };
        let (look, color) = if has_unseen {
            (Pill::Accent, gpui_kit::white())
        } else {
            (Pill::Outline, palette.foreground)
        };
        let button = bare_pill(
            "way-down",
            label.clone(),
            look,
            false,
            palette,
            cx.listener(|this, _, _, cx| {
                this.show_end();
                cx.notify();
            }),
        )
        .shadow_md()
        .child(label)
        .child(Icon::new(IconName::ArrowDown).color(color));
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_3()
                .flex()
                .justify_center()
                .child(button),
        )
    }

    pub fn toggle_file(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.open_files.remove(key) {
            self.open_files.insert(key.to_owned());
        }
        cx.notify();
    }

    pub fn pick_option(&mut self, card_id: &str, index: usize, cx: &mut Context<Self>) {
        self.cards.entry(card_id.to_owned()).or_default().picked = Some(index);
        cx.notify();
    }

    pub fn unfold(&mut self, card_id: &str, cx: &mut Context<Self>) {
        self.cards.entry(card_id.to_owned()).or_default().is_unfolded ^= true;
        cx.notify();
    }

    /// Opens, on the card of a plan, the field where the user writes what to change of it.
    pub fn ask_changes(&mut self, card_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let label = tr!("Ce qu'il faut changer", "What to change");
        let field = cx.new(|cx| TextInput::new(label.clone(), cx).placeholder(label).submit_on_enter());
        let asked = card_id.to_owned();
        cx.subscribe(&field, move |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submitted) {
                this.send_changes(&asked, cx);
            }
        })
        .detach();
        field.focus_handle(cx).focus(window, cx);
        self.cards.entry(card_id.to_owned()).or_default().changes = Some(field);
        cx.notify();
    }

    pub fn drop_changes(&mut self, card_id: &str, cx: &mut Context<Self>) {
        self.cards.entry(card_id.to_owned()).or_default().changes = None;
        cx.notify();
    }

    pub fn send_changes(&mut self, card_id: &str, cx: &mut Context<Self>) {
        let field = self.cards.get(card_id).and_then(|held| held.changes.clone());
        let text = field.map_or_else(String::new, |field| field.read(cx).text().trim().to_owned());
        if text.is_empty() {
            return;
        }
        let (id, answer) = (card_id.to_owned(), CardAnswerInput::Reply { text });
        self.store.update(cx, |store, cx| {
            store.act(answer_key(card_id), cx, move |client| client.answer_card(&id, &answer));
        });
    }

    /// Puts a text in the clipboard and says so for a moment under `id`, its message or its card.
    pub fn copy(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied_id = Some(id.to_owned());
        cx.notify();
        let copied = id.to_owned();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_NOTICE).await;
            let _ = this.update(cx, |this, cx| {
                // Another text copied since keeps its own notice.
                if this.copied_id.as_ref() == Some(&copied) {
                    this.copied_id = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn copy_button(&self, message: &Arc<ChatMessage>, palette: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let is_copied = self.copied_id.as_ref() == Some(&message.id);
        let copied = Arc::clone(message);
        let (name, label) = if is_copied {
            (IconName::Check, tr!("Copié", "Copied"))
        } else {
            (IconName::Copy, tr!("Copier le message", "Copy the message"))
        };
        let id = SharedString::from(format!("copy:{}", message.id));
        round_button(
            id,
            name,
            label,
            32.0,
            palette,
            cx.listener(move |this, _, _, cx| this.copy(&copied.id, copied.text.clone(), cx)),
        )
        .opacity(if is_copied { 1.0 } else { 0.0 })
        .group_hover("message", |style| style.opacity(1.0))
        .focus_visible(|style| style.opacity(1.0))
    }

    /// When a message was written, told under the pointer.
    fn sent_at(&self, message: &ChatMessage, palette: &Palette, cx: &Context<Self>) -> Div {
        div()
            .flex_none()
            .text_size(text::SMALL)
            .line_height(px(16.0))
            .text_color(palette.muted_foreground)
            .opacity(0.0)
            .group_hover("message", |style| style.opacity(1.0))
            .child(format::message_time(&message.created_at, self.store.read(cx).now))
    }

    fn sent(&self, message: &Arc<ChatMessage>, palette: &Palette, cx: &Context<Self>) -> Div {
        let factory = &self.store.read(cx).factory;
        let is_queued = factory
            .activity(&self.key)
            .is_some_and(|activity| activity.queued_message_ids.contains(&message.id));
        let id = format!("message:{}", message.id);
        let text = plain_text(id, &message.text, &factory.agents, &factory.projects, &self.store);
        let withdrawn = Arc::clone(message);
        let (fill, sender) = match &message.sender {
            None => (palette.accent_wash, None),
            Some(sender) => (palette.bubble, Some(sender_line(sender, palette))),
        };
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .children(sender)
            .child(
                div()
                    .flex()
                    .w_full()
                    .justify_end()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.sent_at(message, palette, cx))
                    .child(self.copy_button(message, palette, cx))
                    .child(
                        bubble(fill, text)
                            .max_w(px(512.0))
                            .rounded_br(px(6.0))
                            .when(is_queued, |bubble| bubble.opacity(0.6)),
                    ),
            )
            .when(is_queued, |column| {
                column.child(
                    div()
                        .flex()
                        .gap_2()
                        .text_size(text::SMALL)
                        .text_color(palette.muted_foreground)
                        .child(tr!("En attente", "Queued"))
                        .child(
                            link(format!("withdraw:{}", message.id), tr!("Retirer", "Withdraw"), palette)
                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Withdraw(Arc::clone(&withdrawn))))),
                        ),
                )
            })
    }

    fn said(&self, message: &Arc<ChatMessage>, palette: &Palette, cx: &Context<Self>) -> Div {
        let factory = &self.store.read(cx).factory;
        let id = format!("message:{}", message.id);
        // Each channel the message leads to is a link where the text names it, else under the text.
        let mut words = message.text.clone();
        let mut unnamed = Vec::new();
        for channel_id in linked_channels(message) {
            let title = factory.channel(channel_id).map(|channel| channel_text::title(channel));
            match title.as_ref().and_then(|title| link_channel(&words, title, channel_id)) {
                Some(linked) => words = linked,
                None => unnamed.push((channel_id.clone(), title)),
            }
        }
        let text = markdown(id, &words, &factory.agents, &factory.projects, &self.store);
        let channels = unnamed.into_iter().map(|(channel_id, title)| {
            let store = self.store.clone();
            let label = title.unwrap_or_else(|| tr!("Ouvrir le channel", "Open the channel"));
            div().flex().pl_4().text_size(text::LABEL).child(
                link(format!("channel-of:{}:{channel_id}", message.id), label, palette)
                    .font_weight(FontWeight::NORMAL)
                    .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_channel(&channel_id, cx))),
            )
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(px(6.0))
                    .child(bubble(palette.bubble, text).max_w(px(592.0)).rounded_bl(px(6.0)))
                    .child(self.copy_button(message, palette, cx))
                    .child(self.sent_at(message, palette, cx)),
            )
            .children(channels)
    }

    /// Something Atlas did, told in a line, that the user can undo.
    fn notice(&self, message: &ChatMessage, words: String, palette: &Palette, cx: &Context<Self>) -> Div {
        let undo = message.actions.iter().find_map(|action| match action {
            MessageAction::Undo { is_undone, .. } => Some(*is_undone),
            _ => None,
        });
        let is_undone = undo == Some(true);
        let channel = linked_channels(message).next().filter(|_| !is_undone).cloned();
        let factory = &self.store.read(cx).factory;
        let linked = channel.as_ref().and_then(|channel_id| {
            let title = channel_text::title(factory.channel(channel_id)?);
            let words = link_channel(&words, &title, channel_id)?;
            let id = format!("notice-text:{}", message.id);
            Some(markdown(id, &words, &[], &[], &self.store))
        });
        // A line that does not name its channel leads to it whole.
        let channel = channel.filter(|_| linked.is_none());
        let words = linked.unwrap_or_else(|| div().child(words));
        let key = format!("undo:{}", message.id);
        let failure = self
            .store
            .read(cx)
            .failure(&key, tr!("L'annulation n'a pas abouti.", "The undo did not work."));
        let text = div()
            .id(SharedString::from(format!("notice:{}", message.id)))
            .flex_initial()
            .min_w_0()
            .when(is_undone, |text| text.line_through())
            .child(words)
            .when_some(channel, |text, channel_id| {
                let store = self.store.clone();
                text.cursor_pointer()
                    .hover(|style| style.underline())
                    .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_channel(&channel_id, cx)))
            });
        let habits = message.actions.contains(&MessageAction::Habits).then(|| {
            let store = self.store.clone();
            let label = tr!("Voir mes habitudes", "See my habits");
            link(format!("habits:{}", message.id), label, palette).on_click(move |_, _, cx| {
                store.update(cx, |store, cx| store.show_section(Section::Settings(Tab::Habits), cx));
            })
        });
        div()
            .flex()
            .items_start()
            .gap_2()
            .px_4()
            .text_size(text::LABEL)
            .line_height(px(20.0))
            .text_color(palette.subtle)
            // As high as a line: the icon stays in front of the first one, however long the text.
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(20.0))
                    .items_center()
                    .child(Icon::new(notice_icon(message))),
            )
            .child(text)
            .children(habits.filter(|_| !is_undone))
            .when(undo == Some(false), |line| {
                let (store, message_id, call_key) = (self.store.clone(), message.id.clone(), key.clone());
                line.child(
                    link(key.clone(), tr!("Annuler", "Undo"), palette)
                        .ml_2()
                        .on_click(move |_, _, cx| {
                            let path = routes::path(routes::MESSAGE_UNDO, &[&message_id]);
                            store.update(cx, |store, cx| {
                                store.act(call_key.clone(), cx, move |client| client.post(&path, None));
                            });
                        }),
                )
            })
            .when(is_undone, |line| line.child(tr!("Annulé", "Undone")))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(20.0))
                    .items_center()
                    .child(self.sent_at(message, palette, cx)),
            )
            .children(failure.map(|failure| div().text_color(palette.blocked_text).child(failure)))
    }

    fn answered(&self, message: &Arc<ChatMessage>, palette: &Palette, cx: &Context<Self>) -> Div {
        let factory = &self.store.read(cx).factory;
        let agent = message.agent_id.as_deref().and_then(|id| factory.known_agent(id));
        if let Some(words) = one_line(message, agent.map(AsRef::as_ref)) {
            return self.notice(message, words, palette, cx);
        }
        // Drawn once, live, where the thread last speaks of it: the messages before it keep a line.
        let requests = merge_requests_of(message).map(|urls| {
            let messages = factory.thread(&self.key).map_or(&[][..], |thread| &thread.messages);
            let later = messages.iter().rev().take_while(|later| later.id != message.id);
            let is_told_again = later
                .filter_map(|later| merge_requests_of(later))
                .any(|told| told == urls);
            (urls, is_told_again)
        });
        if let Some((_, true)) = requests.filter(|_| message.kind == MessageKind::MergeRequest) {
            return self.notice(message, message.text.clone(), palette, cx);
        }
        let requests = requests.filter(|(_, is_told_again)| !is_told_again).map(|(urls, _)| {
            let agent_id = message.agent_id.as_deref();
            div().w_full().max_w(px(CARD_WIDTH)).child(merge_request_card(
                &message.id,
                urls,
                agent_id,
                &self.store,
                palette,
                cx,
            ))
        });
        let timed = |shown: Div, enlarge: Option<AnyElement>| {
            div()
                .flex()
                .items_center()
                .w_full()
                .gap(px(6.0))
                .child(shown.flex_1().min_w_0())
                .children(enlarge)
                .child(self.sent_at(message, palette, cx))
        };
        if is_only_ready(message) {
            return match requests {
                Some(requests) => timed(requests, None),
                None => self.notice(message, message.text.clone(), palette, cx),
            };
        }
        let Some(card) = self.card(message, false, palette, cx) else {
            return self.said(message, palette, cx);
        };
        let light = message.card_id.as_ref().and_then(|id| self.highlight(id, palette, cx));
        let shown = div()
            .relative()
            .w_full()
            .max_w(px(CARD_WIDTH))
            .child(card)
            .children(light);
        // The words above a card are those of its author; an alert only says again what its card shows.
        let has_words = message.kind == MessageKind::Card && !message.text.trim().is_empty();
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap_4()
            .when(has_words, |column| column.child(self.said(message, palette, cx)))
            // In a panel there is no more room to give it.
            .child(timed(
                shown,
                (!self.is_narrow).then(|| self.zoom_button(&message.id, palette, cx)),
            ))
            .children(requests)
    }

    /// The card a message shows, in its place or enlarged; none when it only has words.
    fn card(
        &self,
        message: &ChatMessage,
        is_zoomed: bool,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let factory = &self.store.read(cx).factory;
        if !has_card(message, factory) {
            return None;
        }
        let weak = cx.weak_entity();
        let Some(card) = message.card_id.as_ref().and_then(|id| factory.cards.get(id)) else {
            let is_open = |key: &str| is_zoomed || self.open_files.contains(key);
            return Some(chat_card(message, &is_open, is_zoomed, &weak, &self.store, cx));
        };
        let mut held = self.cards.get(&card.id).cloned().unwrap_or_default();
        held.is_copied = self.copied_id.as_ref() == Some(&card.id);
        held.is_zoomed = is_zoomed;
        // A field is drawn in one place at a time.
        if !is_zoomed && self.zoom.is_some() {
            held.changes = None;
        }
        Some(thread_card(card, held, &self.store, &weak, palette, cx))
    }

    fn thinking(&self, palette: &Palette) -> Div {
        let seconds = self.thinking_since.map_or(0, |since| since.elapsed().as_secs());
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .text_size(text::BODY)
            .child(self.orb.clone())
            .child(self.thinking_label.clone())
            .children(format::thinking_time(seconds).map(|time| {
                div()
                    .text_size(text::SMALL)
                    .text_color(palette.muted_foreground)
                    .child(time)
            }))
    }

    fn older(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let key = self.key.clone();
        div().flex().justify_center().child(pill(
            "older",
            tr!("Messages précédents", "Earlier messages"),
            Pill::Outline,
            false,
            palette,
            cx.listener(move |this, _, _, cx| {
                let key = key.clone();
                this.store.update(cx, |store, cx| store.read_thread(key, true, cx));
            }),
        ))
    }

    /// The line between what was read and what came since.
    fn new_messages(palette: &Palette) -> Div {
        let line = || div().flex_1().h(px(1.0)).bg(palette.accent.opacity(0.35));
        div()
            .flex()
            .items_center()
            .gap_3()
            .text_size(text::SMALL)
            .line_height(px(16.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.accent_text)
            .child(line())
            .child(tr!("Nouveaux messages", "New messages"))
            .child(line())
    }

    /// The time of a message, written when it opens the thread or follows a silence.
    fn time(&self, index: usize, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let store = self.store.read(cx);
        let messages = &store.factory.thread(&self.key)?.messages;
        let at = |index: usize| format::parse_date(&messages[index].created_at);
        let is_after_silence = index == 0 || at(index)? - at(index - 1)? > SILENCE;
        is_after_silence.then(|| {
            div()
                .pb_4()
                .text_center()
                .text_size(text::SMALL)
                .line_height(px(16.0))
                .text_color(palette.muted_foreground)
                .child(format::message_time(&messages[index].created_at, store.now))
        })
    }

    fn margin(&self) -> Pixels {
        px(if self.is_narrow { 20.0 } else { 32.0 })
    }

    fn row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let palette = Palette::of(cx);
        let Some(row) = self.rows.get(index) else {
            return div().into_any_element();
        };
        let mut time = None;
        let content = match row {
            Row::Older => self.older(&palette, cx).into_any_element(),
            Row::New => Self::new_messages(&palette).into_any_element(),
            Row::Thinking => self.thinking(&palette).into_any_element(),
            Row::Waiting => waiting_card(&self.store, &palette, cx).unwrap_or_else(|| div().into_any_element()),
            Row::Welcome => self.welcome.clone().into_any_element(),
            Row::Message(id) => {
                let factory = &self.store.read(cx).factory;
                let found = factory.thread(&self.key).and_then(|thread| {
                    let place = thread.messages.iter().position(|message| message.id == *id)?;
                    Some((place, &thread.messages[place]))
                });
                let Some((place, message)) = found else {
                    return div().into_any_element();
                };
                time = self.time(place, &palette, cx);
                match message.role {
                    MessageRole::User => self.sent(message, &palette, cx),
                    MessageRole::Assistant => self.answered(message, &palette, cx),
                }
                .into_any_element()
            }
        };
        let arrived = self.arrivals.get(row).map_or(1.0, |came_at| {
            ((animation_now() - came_at) / ARRIVAL_MS).clamp(0.0, 1.0) as f32
        });
        div()
            .w_full()
            .px(self.margin())
            .pb_4()
            .when(index == 0, |row| row.pt_6())
            .child(
                div()
                    .group("message")
                    .relative()
                    .top(px(4.0 * (1.0 - arrived)))
                    .opacity(arrived)
                    .mx_auto()
                    .w_full()
                    .max_w(px(COLUMN_WIDTH))
                    .children(time)
                    .child(content),
            )
            .into_any_element()
    }
}

/// Whether a message shows a card, which can then be enlarged.
fn has_card(message: &ChatMessage, factory: &Factory) -> bool {
    if message.role == MessageRole::User || one_line(message, None).is_some() || is_only_ready(message) {
        return false;
    }
    let is_known = message
        .card_id
        .as_ref()
        .is_some_and(|id| factory.cards.contains_key(id));
    is_known || !(is_plain_text(message) || message.kind == MessageKind::Card)
}

/// Which conversation wrote a request in the place of the user.
fn sender_line(sender: &MessageSender, palette: &Palette) -> Div {
    let (name, title) = match sender {
        MessageSender::MainThread => (IconName::Agent, channel_text::main_title()),
        MessageSender::Channel { title } => (IconName::Components, title.clone()),
        MessageSender::Task { title } => (IconName::List, title.clone()),
        MessageSender::Discussion { title } => (IconName::Merge, title.clone()),
    };
    div()
        .flex()
        .max_w(px(512.0))
        .items_center()
        .gap(px(6.0))
        .pr_2()
        .text_size(text::SMALL)
        .line_height(px(16.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.muted_foreground)
        .child(Icon::new(name).size(px(13.0)))
        .child(div().min_w_0().truncate().child(title))
}

/// What stands before a line, after what it tells.
fn notice_icon(message: &ChatMessage) -> IconName {
    if let Some(topic) = message.topic {
        return match topic {
            MessageTopic::Handover => IconName::Chat,
            MessageTopic::Archive => IconName::Folder,
            MessageTopic::Habit => IconName::Calendar,
            MessageTopic::Merge => IconName::Merge,
            MessageTopic::Review => IconName::Eye,
            MessageTopic::Setting => IconName::Settings,
            MessageTopic::Start => IconName::Play,
            MessageTopic::Ticket => IconName::Tag,
        };
    }
    match message.kind {
        MessageKind::Launch => IconName::Play,
        MessageKind::Decision => IconName::Branch,
        MessageKind::Workflow => IconName::Roadmap,
        MessageKind::MergeRequest | MessageKind::Delivered => IconName::Merge,
        _ if message.actions.contains(&MessageAction::Habits) => IconName::Calendar,
        _ if linked_channels(message).next().is_some() => IconName::Chat,
        _ => IconName::Info,
    }
}

/// The channels a message leads to.
fn linked_channels(message: &ChatMessage) -> impl Iterator<Item = &String> {
    message.actions.iter().filter_map(|action| match action {
        MessageAction::Channel { channel_id } => Some(channel_id),
        _ => None,
    })
}

/// The merge requests a message brings, which are drawn on their own.
fn merge_requests_of(message: &ChatMessage) -> Option<&[String]> {
    let urls = message.card.as_ref()?.merge_requests.as_slice();
    let is_bringing = matches!(message.kind, MessageKind::MergeRequest | MessageKind::Delivered);
    (is_bringing && !urls.is_empty()).then_some(urls)
}

/// Whether the merge requests of a message say all there is to say.
fn is_only_ready(message: &ChatMessage) -> bool {
    match (message.kind, &message.card) {
        (MessageKind::MergeRequest, _) => true,
        (MessageKind::Delivered, Some(card)) => {
            !card.merge_requests.is_empty() && card.detail.is_none() && card.report.is_none()
        }
        _ => false,
    }
}

/// What a message comes down to when it asks nothing and another part of the window already shows the
/// rest: the progress stands above the field.
fn one_line(message: &ChatMessage, agent: Option<&AgentView>) -> Option<String> {
    match message.kind {
        MessageKind::Notice | MessageKind::Decision | MessageKind::Workflow => Some(message.text.clone()),
        MessageKind::Launch => Some(match agent {
            Some(agent) => tr!("Agent lancé : {}", "Agent launched: {}", agent.title),
            None => message.text.clone(),
        }),
        _ => None,
    }
}

fn bubble(fill: gpui_kit::Hsla, text: Div) -> Div {
    div()
        .min_w_0()
        .px_4()
        .py_3()
        .rounded(px(20.0))
        .bg(fill)
        .child(text.text_size(text::PROSE).line_height(px(22.0)))
}

impl Render for Thread {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        self.follow_zoom(cx);
        let now = animation_now();
        self.arrivals.retain(|_, came_at| now - *came_at < ARRIVAL_MS);
        if !self.arrivals.is_empty() || (self.highlighted.is_some() && !cx.reduce_motion()) {
            frames::request(window, cx);
        }
        // Told at once: a window left behind another one may not be drawn before a message comes.
        self._activation.get_or_insert_with(|| {
            cx.observe_window_activation(window, |this, window, _| this.is_read &= window.is_window_active())
        });
        let thread = self.store.read(cx).factory.thread(&self.key);
        let is_loaded = thread.is_some_and(|thread| thread.is_loaded);
        self.is_read = is_loaded && window.is_window_active() && self.zoom.is_none() && self.is_end_read();
        if self.is_read {
            let (store, key) = (self.store.clone(), self.key.clone());
            cx.defer(move |cx| {
                store.update(cx, |store, cx| match &key {
                    None => store.read_main_thread(cx),
                    Some(id) => store.read_channel(id, cx),
                });
            });
        }
        if self.rows.is_empty() {
            let factory = &self.store.read(cx).factory;
            let hint = match (is_loaded, &self.key) {
                (false, _) => tr!("Lecture du fil...", "Reading the thread..."),
                (true, None) => tr!(
                    "Donnez une idée, un ticket ou une question : je l'oriente vers le bon channel.",
                    "Give an idea, a ticket or a question: I send it to the right channel."
                ),
                // The discussion of a merge request is no channel of the list.
                (true, Some(id)) if factory.channel(id).is_none() => tr!(
                    "Posez vos questions sur cette MR. Je la lis sans y toucher : si vous voulez la changer, je transmets à son channel.",
                    "Ask your questions about this MR. I read it without touching it: to change it, I pass it on to its channel."
                ),
                (true, Some(_)) => tr!(
                    "Dites ce que vous voulez faire ici. Le channel prendra son nom tout seul.",
                    "Say what you want to do here. The channel will find its own name."
                ),
            };
            return div().size_full().px(self.margin()).py_6().child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(px(COLUMN_WIDTH))
                    .text_size(text::PROSE)
                    .text_color(palette.muted_foreground)
                    .child(hint),
            );
        }
        if let Some(cards) = self.zoomed(&palette, cx) {
            return cards;
        }
        let thread = cx.entity();
        let rows = list(self.list.clone(), move |index, _, cx| {
            thread.update(cx, |thread, cx| thread.row(index, cx))
        });
        if self.unseen > 0 && self.is_at_end() {
            self.show_end();
        }
        div()
            .relative()
            .size_full()
            .child(rows.size_full())
            .vertical_scrollbar(&self.list)
            .children(self.way_down(&palette, cx))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::preferences::Preferences;

    fn message(id: &str, role: &str) -> Arc<ChatMessage> {
        Arc::new(
            serde_json::from_value(
                json!({ "id": id, "role": role, "kind": "text", "text": id, "card": null,
                "actions": [], "agentId": null, "channelId": null, "cardId": null, "suggestions": [],
                "createdAt": "2026-01-01T00:00:00Z" }),
            )
            .expect("a message"),
        )
    }

    fn at(id: &str) -> Row {
        Row::Message(id.to_owned())
    }

    #[test]
    fn what_waits_never_parts_a_question_from_its_answer() {
        let mut messages = vec![message("a", "assistant"), message("b", "user")];
        assert_eq!(
            rows(&messages, true, None, Some(Row::Waiting), true),
            [Row::Older, at("a"), Row::Waiting, at("b"), Row::Thinking]
        );
        messages.push(message("c", "assistant"));
        assert_eq!(
            rows(&messages, false, None, Some(Row::Waiting), false),
            [at("a"), at("b"), at("c"), Row::Waiting]
        );
    }

    #[gpui_kit::test]
    fn marks_what_came_since_the_thread_was_read_for_the_whole_visit(cx: &mut gpui_kit::TestAppContext) {
        let key = Some("c".to_owned());
        let written = |id: &str, role: &str, minute: u32| ChatMessage {
            created_at: format!("2026-01-01T00:{minute:02}:00Z"),
            ..ChatMessage::clone(&message(id, role))
        };
        let page = |messages: Vec<ChatMessage>| crate::model::ThreadView {
            channel_id: None,
            messages,
            cards: Vec::new(),
            agents: Vec::new(),
            decisions: Vec::new(),
            launches: Vec::new(),
            has_more: false,
        };
        let read_until = |minute: u32, cx: &mut gpui_kit::TestAppContext| {
            let at = format!("2026-01-01T00:{minute:02}:00Z");
            let channels_read_at = HashMap::from([("c".to_owned(), at)]);
            cx.update(|cx| {
                cx.set_global(Preferences {
                    channels_read_at,
                    ..Preferences::default()
                });
            });
        };
        read_until(1, cx);
        let mut messages = vec![
            written("a", "assistant", 1),
            written("b", "user", 2),
            written("c", "assistant", 3),
        ];
        let mut factory = crate::factory::Factory::default();
        factory.read_thread(&key, page(messages.clone()), false);
        let store = cx.new(|_| Store::showing(factory, Section::Channels, key.clone()));
        let thread = cx.new(|cx| Thread::new(store.clone(), key.clone(), cx));
        let shown = |cx: &gpui_kit::TestAppContext| thread.read_with(cx, |thread, _| thread.rows.clone());
        assert_eq!(shown(cx), [at("a"), at("b"), Row::New, at("c")]);

        // Read, then followed live: the mark stays where it was.
        thread.update(cx, |thread, _| thread.is_read = true);
        read_until(3, cx);
        let mut receive = |id: &str, role: &str, minute: u32, cx: &mut gpui_kit::TestAppContext| {
            messages.push(written(id, role, minute));
            let page = page(messages.clone());
            store.update(cx, |store, cx| {
                store.factory.read_thread(&key, page, false);
                cx.notify();
            });
        };
        receive("d", "assistant", 4, cx);
        assert_eq!(shown(cx), [at("a"), at("b"), Row::New, at("c"), at("d")]);
        read_until(4, cx);

        // Left, then opened again on what came meanwhile.
        store.update(cx, |store, cx| {
            store.section = Section::Tasks;
            cx.notify();
        });
        assert_eq!(shown(cx), [at("a"), at("b"), at("c"), at("d")]);
        receive("e", "assistant", 5, cx);
        store.update(cx, |store, cx| {
            store.section = Section::Channels;
            cx.notify();
        });
        assert_eq!(shown(cx), [at("a"), at("b"), at("c"), at("d"), Row::New, at("e")]);

        // An answer of the user tells he read it all.
        receive("f", "user", 6, cx);
        assert!(!shown(cx).contains(&Row::New));
    }

    #[test]
    fn a_delivery_that_leaves_something_to_read_keeps_its_card() {
        let delivered = |card: serde_json::Value| {
            let mut message = ChatMessage::clone(&message("a", "assistant"));
            message.kind = MessageKind::Delivered;
            message.card = serde_json::from_value(card).expect("a card");
            is_only_ready(&message)
        };
        let urls = json!(["https://example.com/1"]);
        assert!(delivered(
            json!({ "ticketRef": null, "steps": [], "mergeRequests": urls })
        ));
        for card in [
            json!({ "ticketRef": null, "steps": [], "mergeRequests": urls, "detail": "a test fails" }),
            json!({ "ticketRef": null, "steps": [], "mergeRequests": [], "report": "Three causes." }),
        ] {
            assert!(!delivered(card));
        }
    }

    /// The room of the window in these tests.
    const SHEET: gpui_kit::Size<Pixels> = gpui_kit::Size {
        width: px(900.0),
        height: px(600.0),
    };

    #[gpui_kit::test]
    fn the_arrows_go_from_card_to_card_wherever_the_sheet_was_clicked(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            crate::theme::show(false, cx);
            cx.set_global(Preferences::default());
        });
        let delivered = |id: &str| {
            let mut message = ChatMessage::clone(&message(id, "assistant"));
            message.kind = MessageKind::Delivered;
            let card = json!({ "ticketRef": null, "steps": [], "mergeRequests": [], "report": "Three causes." });
            message.card = serde_json::from_value(card).expect("a card");
            message
        };
        let page = crate::model::ThreadView {
            channel_id: None,
            messages: ["a", "b", "c"].map(delivered).into(),
            cards: Vec::new(),
            agents: Vec::new(),
            decisions: Vec::new(),
            launches: Vec::new(),
            has_more: false,
        };
        let key = Some("c".to_owned());
        let mut factory = crate::factory::Factory::default();
        factory.read_thread(&key, page, false);
        let store = cx.new(|_| Store::showing(factory, Section::Channels, key.clone()));
        let window = cx.open_window(SHEET, |_, cx| Thread::new(store, key, cx));
        window
            .update(cx, |thread, window, cx| thread.zoom_on("b", window, cx))
            .expect("a window");
        let cx = &mut gpui_kit::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let mut press = |keys: &str| {
            cx.simulate_keystrokes(keys);
            let shown = window.read_with(cx, |thread, _| {
                thread.zoom.as_ref().map(|zoom| zoom.shown_id().to_owned())
            });
            shown.expect("a window")
        };
        assert_eq!(press("down").as_deref(), Some("c"));
        assert_eq!(press("down").as_deref(), Some("c"), "it is the last one");
        assert_eq!(press("up up").as_deref(), Some("a"));
        // The words of a card, and the button that goes to the next one, take the focus.
        cx.simulate_click(gpui_kit::point(px(450.0), px(160.0)), gpui_kit::Modifiers::default());
        cx.simulate_keystrokes("tab tab");
        let mut press = |keys: &str| {
            cx.simulate_keystrokes(keys);
            let shown = window.read_with(cx, |thread, _| {
                thread.zoom.as_ref().map(|zoom| zoom.shown_id().to_owned())
            });
            shown.expect("a window")
        };
        assert_eq!(press("right").as_deref(), Some("b"));
        assert_eq!(press("escape"), None);
    }

    #[gpui_kit::test]
    fn a_long_text_keeps_its_height_out_of_sight(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            crate::theme::show(false, cx);
            cx.set_global(Preferences::default());
        });
        let said = |id: &str| ChatMessage::clone(&message(id, "assistant"));
        let mut long = said("long");
        long.text = "A paragraph of a long report.\n\n".repeat(300);
        let mut messages = vec![long];
        messages.extend((0..60).map(|index| said(&format!("m{index}"))));
        let page = crate::model::ThreadView {
            channel_id: None,
            messages,
            cards: Vec::new(),
            agents: Vec::new(),
            decisions: Vec::new(),
            launches: Vec::new(),
            has_more: false,
        };
        let key = Some("c".to_owned());
        let mut factory = crate::factory::Factory::default();
        factory.read_thread(&key, page, false);
        let store = cx.new(|_| Store::showing(factory, Section::Channels, key.clone()));
        let window = cx.open_window(SHEET, |_, cx| Thread::new(store, key, cx));
        cx.run_until_parked();
        let height = |cx: &mut gpui_kit::TestAppContext| {
            let measured = window.read_with(cx, |thread, _| thread.list.max_offset_for_scrollbar().y);
            measured.expect("a window")
        };
        let whole = height(cx);
        assert!(whole > px(300.0 * 22.0), "the long text is measured: {whole:?}");
        let draw = |cx: &mut gpui_kit::TestAppContext| {
            window.update(cx, |_, _, cx| cx.notify()).expect("a window");
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .expect("a window");
        };
        // Enough frames without the row for the window to forget what it kept of it.
        for _ in 0..3 {
            draw(cx);
        }
        window
            .update(cx, |thread, _, _| {
                thread.list.pause_following_tail();
                thread.list.scroll_to(gpui_kit::ListOffset::default());
            })
            .expect("a window");
        // The very first frame that shows it again, before anything has time to be read.
        draw(cx);
        assert_eq!(height(cx), whole);
    }

    #[test]
    fn older_messages_leave_the_end_in_place() {
        let (old, new) = ([Row::Older, at("c")], [Row::Older, at("a"), at("b"), at("c")]);
        assert_eq!(kept_rows(&old, &new), (1, 1));
        assert_eq!(kept_rows(&[at("a")], &[at("a"), at("b")]), (1, 0));
        assert_eq!(kept_rows(&[at("a"), at("a")], &[at("a")]), (1, 0));
    }
}
