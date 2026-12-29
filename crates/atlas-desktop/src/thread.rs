// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The messages of a thread, from the first one held to what Atlas is thinking of.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use chrono::TimeDelta;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Div, Entity, EventEmitter, FollowMode, FontWeight,
    HighlightStyle, InteractiveElement, IntoElement, ListAlignment, ListState, ParentElement, Pixels, Render,
    SharedString, StatefulInteractiveElement, Styled, StyledText, Task, Window, div, list, prelude::FluentBuilder, px,
};

use crate::chat_card::{chat_card, is_plain_text};
use crate::factory::ThreadKey;
use crate::format;
use crate::frames;
use crate::markdown::{markdown, plain_text};
use crate::model::{AgentView, ChatMessage, MessageAction, MessageKind, MessageRole, OnboardingStep};
use crate::points::{PointCloud, SharedCloud, point_cloud};
use crate::settings::Tab;
use crate::store::{Section, Store, animation_now};
use crate::theme::{Palette, text};
use crate::thread_card::{CARD_WIDTH, CardUse, thread_card, waiting_card};
use crate::ui::{Pill, bare_pill, link, pill, round_button};
use crate::welcome::Welcome;

/// The column of the messages, in the middle of the sheet.
pub const COLUMN_WIDTH: f32 = 800.0;
const ORB_SIDE: f32 = 22.0;
/// How long the light takes to go over the word that tells Atlas thinks, and away.
const SHIMMER_MS: f64 = 1800.0;
const ARRIVAL_MS: f64 = 300.0;
const COPIED_NOTICE: Duration = Duration::from_millis(1500);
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

/// The master takes back a message that waits its turn.
pub struct Withdraw(pub Arc<ChatMessage>);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Row {
    /// Offers the messages before the first one held.
    Older,
    Message(String),
    /// The channels that wait for the master, in the main thread.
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
    /// How many messages came at the end while the master was reading higher.
    unseen: usize,
    orb: Entity<Orb>,
    thinking_label: Entity<ThinkingLabel>,
    /// The rows that just came, and when: they slide into the thread.
    arrivals: HashMap<Row, f64>,
    /// The message whose text was just copied.
    copied_id: Option<String>,
    open_files: HashSet<String>,
    cards: HashMap<String, CardUse>,
    thinking_since: Option<Instant>,
    _clock: Option<Task<()>>,
}

impl EventEmitter<Withdraw> for Thread {}

/// The rows of a thread. What is `live`, the welcome or what waits, comes after what was said, but before the messages of the
/// master that have no answer yet: his words and their answer stay together.
fn rows(messages: &[Arc<ChatMessage>], has_more: bool, live: Option<Row>, is_busy: bool) -> Vec<Row> {
    let unanswered = messages
        .iter()
        .rev()
        .take_while(|message| message.role == MessageRole::User)
        .count();
    let (said, unanswered) = messages.split_at(messages.len() - unanswered);
    let row = |message: &Arc<ChatMessage>| Row::Message(message.id.clone());
    has_more
        .then_some(Row::Older)
        .into_iter()
        .chain(said.iter().map(row))
        .chain(live)
        .chain(unanswered.iter().map(row))
        .chain(is_busy.then_some(Row::Thinking))
        .collect()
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
            orb: cx.new(|_| Orb::new()),
            thinking_label: cx.new(|_| ThinkingLabel),
            arrivals: HashMap::new(),
            copied_id: None,
            open_files: HashSet::new(),
            cards: HashMap::new(),
            thinking_since: None,
            _clock: None,
        };
        thread.show_end();
        thread.follow(cx);
        thread
    }

    /// Brings the rows up to date, and shows the last one when the end of the thread changed.
    fn follow(&mut self, cx: &mut Context<Self>) {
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
            rows(&thread.messages, thread.has_more, live, is_busy)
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
                let is_from_master = last.is_some_and(|message| message.role == MessageRole::User);
                if is_from_master || self.is_at_end() {
                    self.show_end();
                } else {
                    self.unseen += came;
                }
            }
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

    /// The messages that came under what the master reads, and the way back to them.
    fn unseen(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let label = match self.unseen {
            0 => return None,
            1 => tr!("1 nouveau message", "1 new message"),
            count => tr!("{count} nouveaux messages", "{count} new messages"),
        };
        let button = bare_pill(
            "unseen",
            label.clone(),
            Pill::Accent,
            false,
            palette,
            cx.listener(|this, _, _, cx| {
                this.show_end();
                cx.notify();
            }),
        )
        .shadow_md()
        .child(label)
        .child(Icon::new(IconName::ArrowDown).color(gpui_kit::white()));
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

    fn copy(&mut self, message: &ChatMessage, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(message.text.clone()));
        self.copied_id = Some(message.id.clone());
        cx.notify();
        let message_id = message.id.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_NOTICE).await;
            let _ = this.update(cx, |this, cx| {
                // Another message copied since keeps its own notice.
                if this.copied_id.as_ref() == Some(&message_id) {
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
            cx.listener(move |this, _, _, cx| this.copy(&copied, cx)),
        )
        .opacity(if is_copied { 1.0 } else { 0.0 })
        .group_hover("message", |style| style.opacity(1.0))
        .focus_visible(|style| style.opacity(1.0))
    }

    fn sent(&self, message: &Arc<ChatMessage>, palette: &Palette, cx: &Context<Self>) -> Div {
        let factory = &self.store.read(cx).factory;
        let is_queued = factory
            .activity(&self.key)
            .is_some_and(|activity| activity.queued_message_ids.contains(&message.id));
        let id = format!("message:{}", message.id);
        let text = plain_text(id, &message.text, &factory.agents, &factory.projects, &self.store);
        let withdrawn = Arc::clone(message);
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .child(
                div()
                    .flex()
                    .w_full()
                    .justify_end()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.copy_button(message, palette, cx))
                    .child(
                        bubble(palette.accent_wash, text)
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
        let text = markdown(id, &message.text, &factory.agents, &factory.projects, &self.store);
        let channel = linked_channel(message).map(|channel_id| {
            let store = self.store.clone();
            let label = tr!("Ouvrir le channel", "Open the channel");
            div().flex().pl_4().text_size(text::LABEL).child(
                link(format!("channel-of:{}", message.id), label, palette)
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
                    .child(self.copy_button(message, palette, cx)),
            )
            .children(channel)
    }

    /// Something Atlas did, told in a line, that the master can undo.
    fn notice(&self, message: &ChatMessage, words: String, palette: &Palette, cx: &Context<Self>) -> Div {
        let undo = message.actions.iter().find_map(|action| match action {
            MessageAction::Undo { is_undone } => Some(*is_undone),
            _ => None,
        });
        let channel = linked_channel(message);
        let is_undone = undo == Some(true);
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
            .when_some(channel.filter(|_| !is_undone), |text, channel_id| {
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
            // As high as a line: the arrow stays in front of the first one, however long the text.
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(20.0))
                    .items_center()
                    .child(Icon::new(IconName::ArrowRight)),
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
            .children(failure.map(|failure| div().text_color(palette.blocked_text).child(failure)))
    }

    fn answered(&self, message: &Arc<ChatMessage>, palette: &Palette, cx: &Context<Self>) -> Div {
        let factory = &self.store.read(cx).factory;
        let agent = message.agent_id.as_deref().and_then(|id| factory.known_agent(id));
        if let Some(words) = one_line(message, agent.map(AsRef::as_ref)) {
            let delivery = message
                .card
                .as_ref()
                .filter(|_| message.kind == MessageKind::Delivered)
                .and_then(|card| card.merge_requests.first().cloned());
            let reading = delivery.map(|url| {
                let store = self.store.clone();
                link(format!("read:{}", message.id), tr!("Relire", "Review"), palette).on_click(move |_, _, cx| {
                    let url = Some(url.clone());
                    store.update(cx, |store, cx| store.open_delivery(url, cx));
                })
            });
            return self.notice(message, words, palette, cx).children(reading);
        }
        let card = message.card_id.as_ref().and_then(|id| factory.cards.get(id));
        let weak = cx.weak_entity();
        let shown = if let Some(card) = card {
            let held = self.cards.get(&card.id).copied().unwrap_or_default();
            thread_card(card, held, &self.store, &weak, palette, cx)
        } else if is_plain_text(message) || message.kind == MessageKind::Card {
            return self.said(message, palette, cx);
        } else {
            let is_open = |key: &str| self.open_files.contains(key);
            div()
                .w_full()
                .max_w(px(CARD_WIDTH))
                .child(chat_card(message, &is_open, &weak, &self.store, cx))
                .into_any_element()
        };
        // The words above a card are those of its author; an alert only says again what its card shows.
        let has_words = message.kind == MessageKind::Card && !message.text.trim().is_empty();
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap_4()
            .when(has_words, |column| column.child(self.said(message, palette, cx)))
            .child(shown)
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
        div().flex().justify_center().child(pill(
            "older",
            tr!("Messages précédents", "Earlier messages"),
            Pill::Outline,
            false,
            palette,
            cx.listener(|this, _, _, cx| {
                this.store.update(cx, |store, cx| store.read_thread(true, cx));
            }),
        ))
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

    fn row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let palette = Palette::of(cx);
        let Some(row) = self.rows.get(index) else {
            return div().into_any_element();
        };
        let mut time = None;
        let content = match row {
            Row::Older => self.older(&palette, cx).into_any_element(),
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
            .px_8()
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

/// The channel a message is about, when it leads to one.
fn linked_channel(message: &ChatMessage) -> Option<String> {
    message.actions.iter().find_map(|action| match action {
        MessageAction::Channel { channel_id } => Some(channel_id.clone()),
        _ => None,
    })
}

/// What a message comes down to when it asks nothing and another part of the window already shows the
/// rest: the progress stands above the field, the merge requests have their own card.
fn one_line(message: &ChatMessage, agent: Option<&AgentView>) -> Option<String> {
    match message.kind {
        MessageKind::Notice | MessageKind::Decision | MessageKind::Workflow => Some(message.text.clone()),
        MessageKind::Launch => Some(match agent {
            Some(agent) => tr!("Agent lancé : {}", "Agent launched: {}", agent.title),
            None => message.text.clone(),
        }),
        MessageKind::Delivered => {
            let card = message.card.as_ref()?;
            let is_only_ready = card.detail.is_none() && card.report.is_none();
            let is_review = message.actions.contains(&MessageAction::Deliveries);
            match card.merge_requests.len() {
                _ if !is_only_ready => None,
                0 => None,
                _ if is_review => Some(tr!("La review est prête.", "The review is ready.")),
                1 => Some(tr!("La MR attend votre relecture.", "The MR waits for your review.")),
                _ => Some(tr!(
                    "Les MR attendent votre relecture.",
                    "The MRs wait for your review."
                )),
            }
        }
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
        let now = animation_now();
        self.arrivals.retain(|_, came_at| now - *came_at < ARRIVAL_MS);
        if !self.arrivals.is_empty() {
            frames::request(window, cx);
        }
        if self.rows.is_empty() {
            let is_loaded = self
                .store
                .read(cx)
                .factory
                .thread(&self.key)
                .is_some_and(|thread| thread.is_loaded);
            let hint = match (is_loaded, &self.key) {
                (false, _) => tr!("Lecture du fil...", "Reading the thread..."),
                (true, None) => tr!(
                    "Donnez une idée, un ticket ou une question : je l'oriente vers le bon channel.",
                    "Give an idea, a ticket or a question: I send it to the right channel."
                ),
                (true, Some(_)) => tr!(
                    "Dites ce que vous voulez faire ici. Le channel prendra son nom tout seul.",
                    "Say what you want to do here. The channel will find its own name."
                ),
            };
            return div().size_full().px_8().py_6().child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(px(COLUMN_WIDTH))
                    .text_size(text::PROSE)
                    .text_color(palette.muted_foreground)
                    .child(hint),
            );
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
            .children(self.unseen(&palette, cx))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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
            rows(&messages, true, Some(Row::Waiting), true),
            [Row::Older, at("a"), Row::Waiting, at("b"), Row::Thinking]
        );
        messages.push(message("c", "assistant"));
        assert_eq!(
            rows(&messages, false, Some(Row::Waiting), false),
            [at("a"), at("b"), at("c"), Row::Waiting]
        );
    }

    #[test]
    fn a_delivery_that_leaves_something_to_read_keeps_its_card() {
        let _english = atlas_i18n::scoped(atlas_i18n::Language::En);
        let delivered = |card: serde_json::Value| {
            let mut message = ChatMessage::clone(&message("a", "assistant"));
            message.kind = MessageKind::Delivered;
            message.card = serde_json::from_value(card).expect("a card");
            one_line(&message, None)
        };
        let urls = json!(["https://example.com/1"]);
        assert_eq!(
            delivered(json!({ "ticketRef": null, "steps": [], "mergeRequests": urls })).as_deref(),
            Some("The MR waits for your review.")
        );
        for card in [
            json!({ "ticketRef": null, "steps": [], "mergeRequests": urls, "detail": "a test fails" }),
            json!({ "ticketRef": null, "steps": [], "mergeRequests": [], "report": "Three causes." }),
        ] {
            assert_eq!(delivered(card), None);
        }
    }

    #[test]
    fn older_messages_leave_the_end_in_place() {
        let (old, new) = ([Row::Older, at("c")], [Row::Older, at("a"), at("b"), at("c")]);
        assert_eq!(kept_rows(&old, &new), (1, 1));
        assert_eq!(kept_rows(&[at("a")], &[at("a"), at("b")]), (1, 0));
        assert_eq!(kept_rows(&[at("a"), at("a")], &[at("a")]), (1, 0));
    }
}
