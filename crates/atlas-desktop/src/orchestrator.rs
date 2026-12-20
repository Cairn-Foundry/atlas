// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The panel of the orchestrator: its orb, the thread of the conversation and the composer, on the right of the board.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, DispatchPhase, Div, Entity, EventEmitter, FontWeight,
    HighlightStyle, InteractiveElement, IntoElement, KeyDownEvent, ListAlignment, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Render, Role, SharedString,
    StatefulInteractiveElement, StyleRefinement, Styled, StyledText, Task, Window, canvas, div, list,
    prelude::FluentBuilder, px,
};

use crate::chat_card::{chat_card, is_plain_text};
use crate::client::path_segment;
use crate::composer::Composer;
use crate::format;
use crate::frames;
use crate::icons;
use crate::markdown::{markdown, plain_text};
use crate::model::{ChatMessage, MessageRole};
use crate::points::{PointCloud, SharedCloud, orchestrator_look, point_cloud};
use crate::preferences::Preferences;
use crate::store::{Store, animation_now};
use crate::theme::Palette;
use crate::ui::{KeyboardStop as _, icon_button, tip};

const MIN_WIDTH: f32 = 280.0;
const MAX_WIDTH: f32 = 720.0;
/// What the panel leaves the board at the least, so a wide panel never hides it.
const MIN_BOARD_WIDTH: f32 = 480.0;
/// How much an arrow key moves the border of the panel.
const KEYBOARD_STEP: f32 = 16.0;
const ORB_SIDE: f32 = 22.0;
/// How long the light takes to go over the word that tells the orchestrator thinks, and away.
const SHIMMER_MS: f64 = 1800.0;
const ARRIVAL_MS: f64 = 300.0;
const COPIED_NOTICE: Duration = Duration::from_millis(1500);
const CLOCK_TICK: Duration = Duration::from_secs(1);
/// What is laid out above and under the visible part of the thread, so that a scroll shows no gap.
const OVERDRAW: Pixels = px(400.0);
/// Stands after the last message while the orchestrator thinks.
const THINKING_ROW: &str = "thinking";

/// The turning sphere that stands for the orchestrator, faster while it works.
struct Orb {
    cloud: SharedCloud,
}

impl Orb {
    fn new(is_busy: bool) -> Self {
        let cloud = PointCloud::for_orchestrator();
        cloud.borrow_mut().set_look(orchestrator_look(is_busy));
        Self { cloud }
    }

    fn set_busy(&mut self, is_busy: bool, cx: &mut Context<Self>) {
        self.cloud.borrow_mut().set_look(orchestrator_look(is_busy));
        cx.notify();
    }
}

impl Render for Orb {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let now = animation_now();
        if self.cloud.borrow().is_moving(now) && !cx.reduce_motion() {
            frames::request(window, cx);
        }
        point_cloud(&self.cloud, ORB_SIDE, now, palette.foreground, palette.working)
    }
}

/// The word shown while the orchestrator works, with a light that sweeps over it. A view of its own:
/// the thread is not drawn again at each of its frames.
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
struct Withdraw(Arc<ChatMessage>);

pub struct Thread {
    store: Entity<Store>,
    rows: Vec<String>,
    list: ListState,
    orb: Entity<Orb>,
    thinking_label: Entity<ThinkingLabel>,
    /// The messages that just came, and when: they slide into the thread.
    arrivals: HashMap<String, f64>,
    /// The message whose text was just copied.
    copied_id: Option<String>,
    open_files: HashSet<String>,
    thinking_since: Option<Instant>,
    _clock: Option<Task<()>>,
}

impl EventEmitter<Withdraw> for Thread {}

impl Thread {
    fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, _, cx| {
            this.follow(cx);
            cx.notify();
        })
        .detach();
        let mut thread = Self {
            store,
            rows: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, OVERDRAW),
            orb: cx.new(|_| Orb::new(true)),
            thinking_label: cx.new(|_| ThinkingLabel),
            arrivals: HashMap::new(),
            copied_id: None,
            open_files: HashSet::new(),
            thinking_since: None,
            _clock: None,
        };
        thread.follow(cx);
        thread
    }

    /// Brings the rows up to date, and shows the last one when there are more or fewer of them.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let factory = &self.store.read(cx).factory;
        let is_busy = factory.is_orchestrator_busy;
        let rows: Vec<_> = factory
            .messages
            .iter()
            .map(|message| message.id.clone())
            .chain(is_busy.then(|| THINKING_ROW.to_owned()))
            .collect();
        if rows != self.rows {
            let same = rows.iter().zip(&self.rows).take_while(|(new, old)| new == old).count();
            self.list.splice(same..self.rows.len(), rows.len() - same);
            // What the thread opens on is already there.
            if !self.rows.is_empty() && !cx.reduce_motion() {
                let now = animation_now();
                let came = rows[same..]
                    .iter()
                    .filter(|row| *row != THINKING_ROW && !self.rows.contains(row));
                self.arrivals.extend(came.map(|row| (row.clone(), now)));
            }
            self.rows = rows;
            self.list.scroll_to_end();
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

    pub fn toggle_file(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.open_files.remove(key) {
            self.open_files.insert(key.to_owned());
        }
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
        let (message, strong) = (Arc::clone(message), palette.foreground);
        div()
            .id(SharedString::from(format!("copy:{}", message.id)))
            .px_1()
            .opacity(if is_copied { 1.0 } else { 0.0 })
            .group_hover("message", |style| style.opacity(1.0))
            .hover(move |style| style.text_color(strong))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.copy(&message, cx)))
            .child(if is_copied {
                tr!("Copié", "Copied")
            } else {
                tr!("Copier", "Copy")
            })
    }

    fn sent(&self, message: &Arc<ChatMessage>, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let factory = &store.factory;
        let is_queued = factory.queued_message_ids.contains(&message.id);
        let time = format::message_time(&message.created_at, store.now);
        let id = format!("message:{}", message.id);
        let text = plain_text(id, &message.text, &factory.agents, &factory.projects, &self.store);
        let strong = palette.foreground;
        let withdrawn = Arc::clone(message);
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .child(
                div()
                    .max_w(gpui_kit::relative(0.85))
                    .min_w_0()
                    .rounded(px(18.0))
                    .bg(palette.secondary)
                    .px(px(14.0))
                    .py(px(10.0))
                    .when(is_queued, |bubble| bubble.opacity(0.6))
                    .child(text.text_size(px(14.0)).line_height(px(21.0))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .pr_1()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground)
                    .child(self.copy_button(message, palette, cx))
                    .when(is_queued, |line| {
                        line.child(tr!("En attente", "Queued")).child(
                            div()
                                .id(SharedString::from(format!("withdraw:{}", message.id)))
                                .px_1()
                                .underline()
                                .cursor_pointer()
                                .keyboard_stop(palette)
                                .hover(move |style| style.text_color(strong))
                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Withdraw(Arc::clone(&withdrawn)))))
                                .child(tr!("Retirer", "Withdraw")),
                        )
                    })
                    .child(time),
            )
    }

    fn answered(&self, message: &Arc<ChatMessage>, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let factory = &store.factory;
        let body = if is_plain_text(message) {
            let id = format!("message:{}", message.id);
            markdown(id, &message.text, &factory.agents, &factory.projects, &self.store)
                .text_size(px(14.0))
                .line_height(px(22.0))
                .into_any_element()
        } else {
            let is_open = |key: &str| self.open_files.contains(key);
            chat_card(message, &is_open, &cx.weak_entity(), &self.store, cx)
        };
        div().flex().flex_col().min_w_0().gap_1().child(body).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(palette.muted_foreground)
                .child(format::message_time(&message.created_at, store.now))
                .child(self.copy_button(message, palette, cx)),
        )
    }

    fn thinking(&self, palette: &Palette) -> Div {
        let seconds = self.thinking_since.map_or(0, |since| since.elapsed().as_secs());
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .text_size(px(14.0))
            .child(self.orb.clone())
            .child(self.thinking_label.clone())
            .children(format::thinking_time(seconds).map(|time| {
                div()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground)
                    .child(time)
            }))
    }

    fn row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let palette = Palette::of(cx);
        let content = match self.store.read(cx).factory.messages.get(index) {
            Some(message) if message.role == MessageRole::User => self.sent(message, &palette, cx),
            Some(message) => self.answered(message, &palette, cx),
            None => self.thinking(&palette),
        };
        let arrival = self.rows.get(index).and_then(|row| self.arrivals.get(row));
        let arrived = arrival.map_or(1.0, |came_at| {
            ((animation_now() - came_at) / ARRIVAL_MS).clamp(0.0, 1.0) as f32
        });
        div()
            .group("message")
            .relative()
            .top(px(4.0 * (1.0 - arrived)))
            .opacity(arrived)
            .px_5()
            .pb_6()
            .when(index == 0, |row| row.pt_6())
            .child(content)
            .into_any_element()
    }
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
            return div()
                .size_full()
                .px_5()
                .py_6()
                .text_size(px(14.0))
                .text_color(palette.muted_foreground)
                .child(tr!(
                    "Nouvelle conversation. Donnez un ticket, une idée ou une question.",
                    "New conversation. Give a ticket, an idea or a question."
                ));
        }
        let thread = cx.entity();
        let rows = list(self.list.clone(), move |index, _, cx| {
            thread.update(cx, |thread, cx| thread.row(index, cx))
        });
        div().size_full().child(rows.size_full())
    }
}

/// Where the drag of the border of the panel started.
#[derive(Debug, Clone, Copy)]
struct Resize {
    pointer: Pixels,
    width: f32,
}

pub struct OrchestratorPanel {
    store: Entity<Store>,
    orb: Entity<Orb>,
    thread: Entity<Thread>,
    composer: Entity<Composer>,
    is_busy: bool,
    /// Why the last action on the conversation did not happen.
    notice: Option<String>,
    resize: Option<Resize>,
}

fn clamp_width(width: f32, window_width: f32) -> f32 {
    let max = (window_width - MIN_BOARD_WIDTH).clamp(MIN_WIDTH, MAX_WIDTH);
    width.clamp(MIN_WIDTH, max).round()
}

/// The width picked, or the default one, which grows with the window.
fn panel_width(picked: Option<f32>, window_width: f32) -> f32 {
    let width = picked.unwrap_or(match window_width {
        ..1280.0 => 320.0,
        ..1536.0 => 360.0,
        _ => 400.0,
    });
    clamp_width(width, window_width)
}

impl OrchestratorPanel {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, store, cx| {
            let is_busy = store.read(cx).factory.is_orchestrator_busy;
            if is_busy != this.is_busy {
                this.is_busy = is_busy;
                this.orb.update(cx, |orb, cx| orb.set_busy(is_busy, cx));
            }
            cx.notify();
        })
        .detach();
        let thread = cx.new(|cx| Thread::new(store.clone(), cx));
        cx.subscribe_in(&thread, window, |this, _, Withdraw(message), window, cx| {
            this.withdraw(message, window, cx);
        })
        .detach();
        let is_busy = store.read(cx).factory.is_orchestrator_busy;
        Self {
            orb: cx.new(|_| Orb::new(is_busy)),
            thread,
            composer: cx.new(|cx| Composer::new(store.clone(), window, cx)),
            is_busy,
            notice: None,
            resize: None,
            store,
        }
    }

    fn start_conversation(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
        let answer = self
            .store
            .read(cx)
            .request(cx, |client| client.post("/api/orchestrator/reset", None));
        cx.spawn(async move |this, cx| {
            if let Err(error) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    this.notice = Some(error.message_or(tr!(
                        "Impossible de démarrer une nouvelle conversation.",
                        "Could not start a new conversation."
                    )));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn withdraw(&mut self, message: &Arc<ChatMessage>, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        cx.notify();
        let message = Arc::clone(message);
        let path = format!("/api/messages/{}/withdraw", path_segment(&message.id));
        let answer = self.store.read(cx).request(cx, move |client| client.post(&path, None));
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(()) => this
                    .composer
                    .update(cx, |composer, cx| composer.recall(&message.text, window, cx)),
                Err(error) => {
                    this.notice = Some(error.message_or(tr!(
                        "Impossible de retirer ce message.",
                        "Could not withdraw this message."
                    )));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Follows the pointer wherever it goes until the border is let go.
    fn follow_resize(panel: Entity<Self>, resize: Resize, window: &mut Window) {
        let moved = panel.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            let window_width = window.viewport_size().width.into();
            // On the right of the window: dragging its left border leftwards widens it.
            let width = resize.width + f32::from(resize.pointer - event.position.x);
            cx.global_mut::<Preferences>().orchestrator_width = Some(clamp_width(width, window_width));
            moved.update(cx, |_, cx| cx.notify());
        });
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture {
                panel.update(cx, |panel, cx| {
                    panel.resize = None;
                    Preferences::change(cx, |_| {});
                    cx.notify();
                });
            }
        });
    }

    fn border(&self, width: f32, palette: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let hover = palette.foreground.opacity(0.25);
        let (panel, resize) = (cx.entity(), self.resize);
        div()
            .id("resize")
            .group("resize")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-4.0))
            .w(px(8.0))
            .flex()
            .justify_center()
            .cursor_col_resize()
            .occlude()
            .keyboard_stop(palette)
            .role(Role::Splitter)
            .aria_label(tr!("Largeur de l'orchestrateur", "Width of the orchestrator"))
            .tooltip(tip(tr!(
                "Glisser pour redimensionner, double-cliquer pour revenir à la largeur par défaut",
                "Drag to resize, double-click to restore the default width"
            )))
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, window, cx| {
                // On the right of the window: its left border moves leftwards to widen it.
                let step = match event.keystroke.key.as_str() {
                    "left" => KEYBOARD_STEP,
                    "right" => -KEYBOARD_STEP,
                    _ => return,
                };
                cx.stop_propagation();
                let next = clamp_width(width + step, window.viewport_size().width.into());
                Preferences::change(cx, |preferences| preferences.orchestrator_width = Some(next));
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        this.resize = None;
                        Preferences::change(cx, |preferences| preferences.orchestrator_width = None);
                    } else {
                        this.resize = Some(Resize {
                            pointer: event.position.x,
                            width,
                        });
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(1.0))
                    .h_full()
                    .group_hover("resize", move |style| style.bg(hover)),
            )
            .children(resize.map(|resize| {
                canvas(
                    |_, _, _| {},
                    move |_, (), window: &mut Window, _: &mut App| Self::follow_resize(panel, resize, window),
                )
                .absolute()
            }))
    }
}

impl Render for OrchestratorPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let width = panel_width(
            Preferences::of(cx).orchestrator_width,
            window.viewport_size().width.into(),
        );
        let is_busy = self.is_busy;
        let new_conversation = icon_button(
            "new-conversation",
            icons::NEW_CONVERSATION,
            16.0,
            36.0,
            tr!("Nouvelle conversation", "New conversation"),
            &palette,
            cx.listener(move |this, _, _, cx| {
                if !is_busy {
                    this.start_conversation(cx);
                }
            }),
        );
        div()
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .w(px(width))
            .h_full()
            .border_l_1()
            .border_color(palette.border)
            .bg(palette.background)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(56.0))
                    .items_center()
                    .gap(px(10.0))
                    .border_b_1()
                    .border_color(palette.border)
                    .pl_5()
                    .pr_3()
                    .child(self.orb.clone())
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr!("Orchestrateur", "Orchestrator")),
                    )
                    .child(
                        new_conversation
                            .ml_auto()
                            .when(is_busy, |button| button.opacity(0.4).cursor_default()),
                    ),
            )
            .children(self.notice.clone().map(|notice| {
                div()
                    .border_b_1()
                    .border_color(palette.line)
                    .px_5()
                    .py_2()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground)
                    .child(notice)
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.thread.clone().cached(StyleRefinement::default().size_full())),
            )
            .child(self.composer.clone())
            .child(self.border(width, &palette, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_grows_with_the_window_and_leaves_the_board_its_share() {
        assert_eq!(panel_width(None, 1200.0), 320.0);
        assert_eq!(panel_width(None, 1440.0), 360.0);
        assert_eq!(panel_width(None, 1600.0), 400.0);
        assert_eq!(panel_width(Some(700.0), 1000.0), 520.0);
        assert_eq!(panel_width(Some(700.0), 600.0), MIN_WIDTH);
        assert_eq!(panel_width(Some(900.0), 2000.0), MAX_WIDTH);
    }
}
