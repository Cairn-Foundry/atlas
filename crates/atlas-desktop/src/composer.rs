// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the master writes in a thread: mentions, history on the arrows, broadcast, and the stop of a run.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use adret::theme::ActiveTheme as _;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::component::input::{Enter, Escape, IndentInline, InputEvent, MoveDown, MoveUp, Textarea, TextareaState};
use gpui_kit::{
    Action, AnyElement, App, AppContext as _, Bounds, Context, Entity, Focusable as _, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Pixels, Render, ScrollHandle, StatefulInteractiveElement, Styled, TextRun,
    Window, canvas, div, font, prelude::FluentBuilder, px, relative,
};
use serde_json::json;

use crate::channel_text;
use crate::factory::ThreadKey;
use crate::mentions::{self, MentionTarget};
use crate::message_history::{Browse, recall_next, recall_previous};
use crate::model::{MessageRole, OnboardingStep};
use crate::store::{LanguageChanged, Store};
use crate::text_menu;
use crate::theme::{MONO_FONT, Palette, SANS_FONT, text};
use crate::thread::is_from_master;
use crate::ui::{KeyboardStop as _, link, send_button, tip};

const TEXT_SIZE: Pixels = px(15.0);
const LINE_HEIGHT: Pixels = px(22.0);
/// What the field keeps around its text, at its default size.
const FIELD_PADDING_X: Pixels = px(10.0);
const FIELD_PADDING_Y: Pixels = px(8.0);
const MIN_ROWS: usize = 1;
const MAX_ROWS: usize = 12;
const SIDE: f32 = 48.0;

/// What the mention being typed may name.
struct Suggestions {
    /// The place of its `@`, then of the caret.
    range: Range<usize>,
    targets: Vec<MentionTarget>,
}

pub struct Composer {
    store: Entity<Store>,
    /// The thread its messages go to.
    key: ThreadKey,
    field: Entity<TextareaState>,
    /// The width the text wraps in, known once the field is laid out.
    field_width: Rc<Cell<Pixels>>,
    is_broadcast: bool,
    is_sending: bool,
    error: Option<String>,
    /// What was typed when a withdrawn message took its place, the last one first to come back.
    set_aside: Vec<String>,
    browse: Option<Browse>,
    highlighted: usize,
    list_scroll: ScrollHandle,
    /// The list closed with Escape, until the text changes.
    is_list_closed: bool,
}

/// The agents come before the projects.
fn count_agents(targets: &[MentionTarget]) -> usize {
    targets
        .iter()
        .take_while(|target| matches!(target, MentionTarget::Agent(_)))
        .count()
}

/// Whether soft wrapping leaves the caret on the first and on the last visual line of the text.
fn caret_lines(text: &str, caret: usize, width: Pixels, window: &Window) -> (bool, bool) {
    let before = text.get(..caret).unwrap_or(text);
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let end = text[start..].find('\n').map_or(text.len(), |at| start + at);
    let line = &text[start..end];
    let run = TextRun {
        len: line.len(),
        font: font(SANS_FONT),
        color: gpui_kit::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_text(line.to_owned().into(), TEXT_SIZE, &[run], Some(width), None);
    let (row, rows) = match shaped.as_ref().ok().and_then(|lines| lines.first()) {
        Some(shaped) => (
            shaped
                .position_for_index(caret - start, LINE_HEIGHT)
                .map_or(0, |position| (position.y / LINE_HEIGHT).round() as usize),
            shaped.wrap_boundaries().len() + 1,
        ),
        None => (0, 1),
    };
    (start == 0 && row == 0, end == text.len() && row + 1 == rows)
}

impl Composer {
    pub fn new(store: Entity<Store>, key: ThreadKey, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(MIN_ROWS, MAX_ROWS)
                .submit_on_enter(true)
        });
        cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.is_list_closed = false;
                this.highlighted = 0;
                this.list_scroll.scroll_to_item(0);
                cx.notify();
            }
            InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
            InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => cx.notify(),
        })
        .detach();
        // The caret moves without a change of the text: the mention under it is another one.
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&store, |_, _, _: &LanguageChanged, cx| cx.notify())
            .detach();
        Self {
            store,
            key,
            field,
            field_width: Rc::default(),
            is_broadcast: false,
            is_sending: false,
            error: None,
            set_aside: Vec::new(),
            browse: None,
            highlighted: 0,
            list_scroll: ScrollHandle::new(),
            is_list_closed: false,
        }
    }

    fn placeholder(&self, cx: &App) -> String {
        if self.is_broadcast {
            return tr!("Message pour tous les agents", "Message for all agents");
        }
        let factory = &self.store.read(cx).factory;
        let Some(id) = &self.key else {
            return if factory.onboarding == OnboardingStep::Done {
                tr!("Demandez n'importe quoi", "Ask anything")
            } else {
                tr!("Ou répondez avec vos mots", "Or answer in your own words")
            };
        };
        match factory.channel(id) {
            Some(channel) if channel.archived_at.is_some() => {
                tr!("Écrire ici rouvre le channel", "Writing here reopens the channel")
            }
            Some(channel) => tr!("Répondre dans {}", "Reply in {}", channel_text::title(channel)),
            // The discussion of a merge request is no channel of the list.
            None => tr!("Une question sur cette MR", "A question about this MR"),
        }
    }

    pub fn is_broadcast(&self) -> bool {
        self.is_broadcast
    }

    pub fn set_broadcast(&mut self, is_broadcast: bool, cx: &mut Context<Self>) {
        self.is_broadcast = is_broadcast;
        cx.notify();
    }

    fn text(&self, cx: &App) -> String {
        self.field.read(cx).value().to_string()
    }

    fn put(&self, text: &str, caret: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| {
            field.set_value(text.to_owned(), window, cx);
            field.set_selected_range(caret..caret, cx);
        });
    }

    /// Puts a withdrawn message back in the field. What was typed there waits aside until this one
    /// is sent or dropped.
    pub fn recall(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.text(cx);
        if !typed.trim().is_empty() && typed != text {
            self.set_aside.push(typed);
        }
        self.browse = None;
        self.put(text, text.len(), window, cx);
        self.field.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    /// Empties the field, which gets back what was typed before a message came back in it.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.set_aside.pop().unwrap_or_default();
        self.put(&typed, typed.len(), window, cx);
        cx.notify();
    }

    /// Whether leaving loses nothing: no word typed, kept aside or on its way.
    pub fn is_untouched(&self, cx: &App) -> bool {
        !self.is_sending && self.set_aside.is_empty() && self.text(cx).trim().is_empty()
    }

    /// Writes what the master wants to talk about, after what he already typed.
    pub fn quote(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.text(cx);
        let text = if typed.trim().is_empty() {
            words.to_owned()
        } else {
            format!("{}\n\n{words}", typed.trim_end())
        };
        self.put(&text, text.len(), window, cx);
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    fn suggestions(&self, window: &Window, cx: &App) -> Option<Suggestions> {
        let field = self.field.read(cx);
        if self.is_list_closed || !field.focus_handle(cx).is_focused(window) {
            return None;
        }
        let (text, caret) = (field.value(), field.cursor());
        let (start, query) = mentions::active_query(&text, caret)?;
        let factory = &self.store.read(cx).factory;
        let targets = mentions::candidates(query, &factory.agents, &factory.projects);
        (!targets.is_empty()).then_some(Suggestions {
            range: start..caret,
            targets,
        })
    }

    fn pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(suggestions) = self.suggestions(window, cx) else {
            return;
        };
        if let Some(target) = suggestions.targets.get(index) {
            let Range { start, end } = suggestions.range;
            let (text, caret) = mentions::insert(&self.text(cx), start, end, target.name());
            self.put(&text, caret, window, cx);
        }
    }

    /// The arrows: in the list of mentions when it is open, else in the messages already sent.
    /// False leaves the key to the field.
    fn press_arrow(&mut self, is_up: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(suggestions) = self.suggestions(window, cx) {
            let count = suggestions.targets.len();
            self.highlighted = (self.highlighted + if is_up { count - 1 } else { 1 }) % count;
            let agent_count = count_agents(&suggestions.targets);
            let is_second_group = agent_count > 0 && self.highlighted >= agent_count;
            // The title of each group is an item of the list too.
            let item = self.highlighted + 1 + usize::from(is_second_group);
            self.list_scroll
                .scroll_to_item(if self.highlighted == 0 { 0 } else { item });
            cx.notify();
            return true;
        }
        let field = self.field.read(cx);
        if !field.selected_range().is_empty() {
            return false;
        }
        let text = field.value().to_string();
        let (is_first, is_last) = caret_lines(&text, field.cursor(), self.field_width.get(), window);
        if !(if is_up { is_first } else { is_last }) {
            return false;
        }
        let sent: Vec<_> = self
            .store
            .read(cx)
            .factory
            .thread(&self.key)
            .into_iter()
            .flat_map(|thread| &thread.messages)
            .filter(|message| is_from_master(message))
            .map(|message| message.text.clone())
            .collect();
        // An edit, a picked mention or a cleared field all end browsing: the text is no longer the recalled one.
        let browse = self.browse.take().filter(|browse| browse.recalled == text);
        let found = if is_up {
            recall_previous(&sent, browse.as_ref(), &text).map(|found| (Some(found.clone()), found.recalled))
        } else {
            recall_next(&sent, browse.as_ref())
        };
        let Some((next, shown)) = found else {
            self.browse = browse;
            return false;
        };
        self.browse = next;
        self.put(&shown, shown.len(), window, cx);
        true
    }

    /// Enter and tab pick the highlighted mention while the list is open.
    fn press_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_open = self.suggestions(window, cx).is_some();
        if is_open {
            self.pick(self.highlighted, window, cx);
        }
        is_open
    }

    fn press_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_open = self.suggestions(window, cx).is_some();
        if is_open {
            self.is_list_closed = true;
            cx.notify();
        }
        is_open
    }

    /// Reads a key before the field does, which does not get it once it was used here.
    fn before_field<A: Action>(
        cx: &Context<Self>,
        press: impl Fn(&mut Self, &A, &mut Window, &mut Context<Self>) -> bool + 'static,
    ) -> impl Fn(&A, &mut Window, &mut App) + 'static {
        cx.listener(move |this, action: &A, window, cx| {
            if press(this, action, window, cx) {
                cx.stop_propagation();
            }
        })
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text(cx);
        self.send_text(&text, window, cx);
    }

    /// Sends words of the master: those of the field, or a reply that was offered.
    pub fn send_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.trim().to_owned();
        if text.is_empty() || self.is_sending {
            return;
        }
        self.is_sending = true;
        self.error = None;
        cx.notify();
        self.store.update(cx, |store, _| store.keep_channel(&self.key));
        let store = self.store.read(cx);
        let (agents, projects) = mentions::mentioned(&text, &store.factory.agents, &store.factory.projects);
        let body = json!({ "text": text, "channelId": self.key, "broadcast": self.is_broadcast, "mentions": agents,
            "projects": projects });
        let answer = store.request(cx, move |client| client.post(routes::MESSAGES, Some(&body)));
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.is_sending = false;
                match answer {
                    Ok(()) => {
                        // What was typed while the message was leaving stays in the field.
                        if this.text(cx).trim() == text {
                            this.clear(window, cx);
                        }
                        this.browse = None;
                        this.is_broadcast = false;
                    }
                    Err(crate::client::ApiError::Refused(reason)) => {
                        this.error = Some(tr!(
                            "Le message n'est pas parti : {reason}",
                            "The message was not sent: {reason}"
                        ));
                    }
                    Err(crate::client::ApiError::Unreachable) => {
                        this.error = Some(tr!(
                            "Le message n'est pas parti. Le daemon répond-il ?",
                            "The message was not sent. Is the daemon answering?"
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The message the running request answers: the last one that does not wait for its turn.
    fn message_under_way(&self, cx: &App) -> Option<String> {
        let factory = &self.store.read(cx).factory;
        let queued = factory.activity(&self.key).map(|activity| &activity.queued_message_ids);
        let mut sent = factory.thread(&self.key)?.messages.iter().rev();
        let message = sent.find(|message| {
            message.role == MessageRole::User && queued.is_none_or(|queued| !queued.contains(&message.id))
        })?;
        // The words of another conversation are not his to take back.
        is_from_master(message).then(|| message.text.clone())
    }

    fn stop(&mut self, run_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        cx.notify();
        let stopped = self.message_under_way(cx);
        let path = routes::path(routes::ORCHESTRATOR_RUN_STOP, &[run_id]);
        let answer = self.store.read(cx).request(cx, move |client| client.post(&path, None));
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| match (answer, stopped) {
                (Ok(()), Some(text)) => this.recall(&text, window, cx),
                (Ok(()), None) => {}
                (Err(error), _) => {
                    this.error =
                        Some(error.message_or(tr!("Impossible d'arrêter la requête.", "Could not stop the request.")));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn suggestion(&self, index: usize, target: &MentionTarget, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let title = match target {
            MentionTarget::Agent(agent) if agent.title != agent.ticket_ref => Some(agent.title.clone()),
            MentionTarget::Agent(_) => None,
            MentionTarget::Project(project) => Some(project.path.clone()),
        };
        div()
            .id(("mention", index))
            .flex()
            .flex_none()
            .min_h(px(40.0))
            .items_center()
            .gap(px(10.0))
            .rounded(px(12.0))
            .px(px(10.0))
            .text_size(text::LABEL)
            .when(index == self.highlighted, |line| line.bg(palette.secondary))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.highlighted != index {
                    this.highlighted = index;
                    cx.notify();
                }
            }))
            // On the press: a click would first take the focus off the field, which closes the list.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.pick(index, window, cx);
                }),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(MONO_FONT)
                    .text_size(text::SMALL)
                    .child(target.name().to_owned()),
            )
            .children(title.map(|title| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.muted_foreground)
                    .child(title)
            }))
            .into_any_element()
    }

    fn suggestion_list(&self, targets: &[MentionTarget], palette: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let agent_count = count_agents(targets);
        let group = |label: String, range: Range<usize>| {
            let title = (!range.is_empty()).then(|| {
                div()
                    .flex_none()
                    .px(px(10.0))
                    .pt_1()
                    .text_size(text::SMALL)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.subtle)
                    .child(label)
                    .into_any_element()
            });
            title
                .into_iter()
                .chain(range.map(|index| self.suggestion(index, &targets[index], palette, cx)))
        };
        div()
            .id("mentions")
            .absolute()
            .left_0()
            .right_0()
            .bottom(relative(1.0))
            .mb_2()
            .occlude()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(320.0))
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .rounded(px(18.0))
            .border_1()
            .border_color(palette.border)
            .bg(palette.card)
            .shadow(vec![cx.theme().shadow_float()])
            .p(px(6.0))
            .children(group("Agents".to_owned(), 0..agent_count))
            .children(group(tr!("Projets", "Projects"), agent_count..targets.len()))
    }

    fn main_button(&self, is_empty: bool, palette: &Palette, cx: &Context<Self>) -> impl IntoElement {
        let run_id = self
            .store
            .read(cx)
            .factory
            .activity(&self.key)
            .and_then(|activity| activity.stoppable_run_id.clone())
            .filter(|_| is_empty);
        if let Some(run_id) = run_id {
            let label = tr!("Arrêter", "Stop");
            return div()
                .id("stop")
                .flex()
                .flex_none()
                .size(px(SIDE))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(palette.accent)
                .keyboard_stop(palette)
                .aria_label(label.clone())
                .tooltip(tip(label))
                .cursor_pointer()
                .on_click(cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    // The second click of a double click on Send lands here once the field empties.
                    if event.click_count() <= 1 {
                        this.stop(&run_id, window, cx);
                    }
                }))
                .child(div().size(px(12.0)).rounded(px(3.0)).bg(gpui_kit::white()));
        }
        let can_send = !is_empty && !self.is_sending;
        send_button(
            "send",
            SIDE,
            can_send,
            palette,
            cx.listener(|this, _, window, cx| this.send(window, cx)),
        )
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let suggestions = self.suggestions(window, cx);
        let list = suggestions.map(|found| {
            self.highlighted = self.highlighted.min(found.targets.len() - 1);
            self.suggestion_list(&found.targets, &palette, cx).into_any_element()
        });
        let is_focused = self.field.focus_handle(cx).is_focused(window);
        let is_empty = self.text(cx).trim().is_empty();
        let width = Rc::clone(&self.field_width);
        let field = div()
            .flex_1()
            .min_w_0()
            .min_h(px(SIDE))
            .rounded(px(SIDE / 2.0))
            .border_1()
            .border_color(if is_focused { palette.accent } else { palette.border })
            .bg(palette.background)
            .px(px(10.0))
            .py(px(4.0))
            .capture_action(Self::before_field(cx, |this, _: &MoveUp, window, cx| {
                this.press_arrow(true, window, cx)
            }))
            .capture_action(Self::before_field(cx, |this, _: &MoveDown, window, cx| {
                this.press_arrow(false, window, cx)
            }))
            .capture_action(Self::before_field(cx, |this, enter: &Enter, window, cx| {
                !enter.shift && this.press_pick(window, cx)
            }))
            .capture_action(Self::before_field(cx, |this, _: &IndentInline, window, cx| {
                this.press_pick(window, cx)
            }))
            .capture_action(Self::before_field(cx, |this, _: &Escape, window, cx| {
                this.press_escape(window, cx)
            }))
            .child(
                div()
                    .relative()
                    .text_size(TEXT_SIZE)
                    .line_height(LINE_HEIGHT)
                    .child(
                        canvas(
                            move |bounds: Bounds<Pixels>, _, _| width.set(bounds.size.width),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(FIELD_PADDING_X)
                        .right(FIELD_PADDING_X),
                    )
                    // The field draws its own on a single line, cut at the edge.
                    .when(self.field.read(cx).value().is_empty(), |field| {
                        field.child(
                            div()
                                .absolute()
                                .top(FIELD_PADDING_Y)
                                .left(FIELD_PADDING_X)
                                .right(FIELD_PADDING_X)
                                .truncate()
                                .text_color(palette.muted_foreground)
                                .child(self.placeholder(cx)),
                        )
                    })
                    // Before the field, which would open the menu of the system.
                    .capture_any_mouse_down({
                        let focus = self.field.focus_handle(cx);
                        move |event, window, cx| {
                            if event.button == MouseButton::Right {
                                focus.focus(window, cx);
                                text_menu::open(event.position, text_menu::writing_rows(&focus), window, cx);
                            }
                        }
                    })
                    .child(Textarea::new(&self.field).appearance(false).aria_label("Message")),
            );
        div()
            .relative()
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(10.0))
                    .child(field)
                    .child(self.main_button(is_empty, &palette, cx)),
            )
            .when(!self.set_aside.is_empty(), |column| {
                column.child(
                    div()
                        .mt_2()
                        .flex()
                        .gap_2()
                        .text_size(text::SMALL)
                        .text_color(palette.muted_foreground)
                        .child(tr!(
                            "Votre brouillon revient après l'envoi.",
                            "Your draft comes back once this is sent."
                        ))
                        .child(
                            link(
                                "drop-recalled".to_owned(),
                                tr!("Abandonner ce message", "Drop this message"),
                                &palette,
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx))),
                        ),
                )
            })
            .children(self.error.clone().map(|error| {
                div()
                    .mt_2()
                    .text_size(text::SMALL)
                    .text_color(palette.blocked_text)
                    .child(error)
            }))
            .children(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::factory::tests::loaded;
    use crate::store::Section;

    #[gpui_kit::test]
    fn a_withdrawn_message_takes_the_place_of_a_draft_that_comes_back(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            crate::theme::show(false, cx);
        });
        let store = cx.new(|_| Store::showing(loaded(), Section::Channels, None));
        let window = cx.add_window(|window, cx| Composer::new(store, None, window, cx));
        let texts = window.update(cx, |composer, window, cx| {
            composer.put("a draft", 7, window, cx);
            composer.recall("sent too soon", window, cx);
            let recalled = composer.text(cx);
            composer.put("", 0, window, cx);
            assert!(!composer.is_untouched(cx), "the draft still waits aside");
            composer.clear(window, cx);
            let restored = composer.text(cx);
            composer.clear(window, cx);
            (recalled, restored, composer.is_untouched(cx))
        });
        let (recalled, restored, is_untouched) = texts.expect("a window");
        assert_eq!((recalled.as_str(), restored.as_str()), ("sent too soon", "a draft"));
        assert!(is_untouched);
    }

    #[gpui_kit::test]
    fn the_message_under_way_is_not_one_that_waits(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            crate::theme::show(false, cx);
        });
        // The second message of that factory is queued behind the first.
        let store = cx.new(|_| Store::showing(loaded(), Section::Channels, None));
        let window = cx.add_window(|window, cx| Composer::new(store, None, window, cx));
        let text = window.update(cx, |composer, _, cx| composer.message_under_way(cx));
        assert_eq!(text.expect("a window").as_deref(), Some("one"));
    }
}
