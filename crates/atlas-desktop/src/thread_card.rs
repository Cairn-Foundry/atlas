// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cards the master answers in a thread, the progress of an agent, and the channels that wait for him.

use std::sync::Arc;

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, WeakEntity, div, prelude::FluentBuilder, px,
};

use crate::channel_text;
use crate::markdown::{is_external_link, markdown};
use crate::model::{
    AgentStepView, AgentView, CardAnswer, CardContent, CardKind, CardOption, CardState, CardView, ChannelView,
    StepState,
};
use crate::recap::field_title;
use crate::store::Store;
use crate::theme::{MONO_FONT, Palette, text};
use crate::thread::Thread;
use crate::ui::{KeyboardStop as _, Pill, call_pill, disc, pill};
use crate::workflow::elapsed_label;

pub const CARD_WIDTH: f32 = 600.0;
/// The corners of what lies against the outline of a card, inside it.
pub const FRAME_INNER_RADIUS: Pixels = px(19.0);
/// What is shown of the parts of a plan before the master unfolds them.
const FOLDED_HEIGHT: f32 = 220.0;
/// Steps shown side by side at most: past that, they are read in the workflow panel.
const MAX_STEPS: usize = 6;

/// The outline every card of a thread shares.
pub fn frame(palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(CARD_WIDTH))
        .min_w_0()
        .overflow_hidden()
        .rounded(FRAME_INNER_RADIUS + px(1.0))
        .border_1()
        .border_color(palette.line)
        .bg(palette.background)
        .text_size(text::BODY)
        .line_height(px(20.0))
}

pub fn footer(palette: &Palette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .px_4()
        .py_3()
        .border_t_1()
        .border_color(palette.line)
}

/// The disc of a radio button.
pub fn radio(is_picked: bool, palette: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .size(px(18.0))
        .items_center()
        .justify_center()
        .rounded_full()
        .border(px(1.5))
        .border_color(if is_picked {
            palette.accent
        } else {
            palette.control_border
        })
        .when(is_picked, |ring| ring.child(crate::ui::dot(10.0, palette.accent)))
}

/// One choice among several: its name, what it means, and whether it is the picked one.
pub fn option_row(
    id: impl Into<gpui_kit::ElementId>,
    label: &str,
    detail: Option<&str>,
    is_advised: bool,
    is_picked: bool,
    palette: &Palette,
) -> gpui_kit::Stateful<Div> {
    let hover = palette.bubble;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py(px(7.0))
        .rounded(px(12.0))
        .cursor_pointer()
        .keyboard_stop(palette)
        .role(Role::RadioButton)
        .aria_label(label.to_owned())
        .aria_selected(is_picked)
        .map(|row| {
            if is_picked {
                row.bg(palette.accent_wash)
            } else {
                row.hover(move |style| style.bg(hover))
            }
        })
        .child(radio(is_picked, palette))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(label.to_owned()))
                .children(detail.map(|detail| {
                    div()
                        .text_size(text::LABEL)
                        .line_height(px(18.0))
                        .text_color(palette.subtle)
                        .child(detail.to_owned())
                })),
        )
        .when(is_advised, |row| {
            row.child(
                div()
                    .flex_none()
                    .rounded(px(11.0))
                    .bg(palette.background)
                    .px(px(10.0))
                    .py(px(3.0))
                    .text_size(text::SMALL)
                    .line_height(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.accent_text)
                    .child(tr!("Conseillé", "Advised")),
            )
        })
}

/// What the thread keeps of a card: the option picked, and whether its parts are unfolded.
#[derive(Debug, Clone, Copy, Default)]
pub struct CardUse {
    pub picked: Option<usize>,
    pub is_unfolded: bool,
}

/// The option shown as picked until the master picks one: the advised one, else the first.
fn default_option(options: &[CardOption]) -> usize {
    options.iter().position(|option| option.is_advised).unwrap_or_default()
}

pub fn answer_key(card_id: &str) -> String {
    format!("card:{card_id}")
}

struct Drawing<'a> {
    card: &'a CardView,
    store: &'a Entity<Store>,
    thread: &'a WeakEntity<Thread>,
    palette: &'a Palette,
    cx: &'a App,
}

impl Drawing<'_> {
    fn answer(&self, label: String, look: Pill, answer: CardAnswer) -> AnyElement {
        let key = answer_key(&self.card.id);
        let (store, card_id, call_key) = (self.store.clone(), self.card.id.clone(), key.clone());
        call_pill(
            &key,
            label,
            look,
            self.store.read(self.cx),
            self.palette,
            move |_, _, cx| {
                let (card_id, answer) = (card_id.clone(), answer.clone());
                store.update(cx, |store, cx| {
                    store.act(call_key.clone(), cx, move |client| {
                        client.answer_card(&card_id, &answer)
                    });
                });
            },
        )
        .into_any_element()
    }

    fn open_session(&self, label: String, look: Pill) -> Option<AnyElement> {
        let agent_id = self.card.agent_id.clone()?;
        self.store.read(self.cx).factory.agent(&agent_id)?;
        let store = self.store.clone();
        let id = SharedString::from(format!("session:{}", self.card.id));
        Some(
            pill(id, label, look, false, self.palette, move |_, _, cx| {
                store.update(cx, |store, cx| store.open_agent(&agent_id, cx));
            })
            .into_any_element(),
        )
    }

    fn text(&self, part: &str, text: &str) -> Div {
        let factory = &self.store.read(self.cx).factory;
        let id = format!("card:{}:{part}", self.card.id);
        markdown(id, text, &factory.agents, &factory.projects, self.store)
            .text_size(text::BODY)
            .line_height(px(20.0))
            .text_color(self.palette.subtle)
    }

    fn sections(&self, content: &CardContent, is_unfolded: bool) -> Option<Div> {
        if content.sections.is_empty() {
            return None;
        }
        let parts = content.sections.iter().map(|section| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(field_title(&section.name)),
                )
                .child(self.text(&section.name, &section.text))
        });
        let length: usize = content.sections.iter().map(|section| section.text.len()).sum();
        let is_long = length > 500;
        let (thread, card_id) = (self.thread.clone(), self.card.id.clone());
        let more = is_long.then(|| {
            div()
                .id(SharedString::from(format!("unfold:{card_id}")))
                .text_color(self.palette.accent_text)
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .keyboard_stop(self.palette)
                .on_click(move |_, _, cx| {
                    let _ = thread.update(cx, |thread, cx| thread.unfold(&card_id, cx));
                })
                .child(if is_unfolded {
                    tr!("Voir moins", "Show less")
                } else {
                    tr!("Tout lire", "Read it all")
                })
        });
        Some(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .gap_3()
                        .when(is_long && !is_unfolded, |column| {
                            column.max_h(px(FOLDED_HEIGHT)).overflow_hidden()
                        })
                        .children(parts),
                )
                .children(more),
        )
    }

    fn options(&self, content: &CardContent, picked: usize) -> impl Iterator<Item = AnyElement> {
        content.options.iter().enumerate().map(move |(index, option)| {
            let (thread, card_id) = (self.thread.clone(), self.card.id.clone());
            option_row(
                SharedString::from(format!("option:{card_id}:{index}")),
                &option.label,
                option.detail.as_deref(),
                option.is_advised,
                index == picked,
                self.palette,
            )
            .on_click(move |_, _, cx| {
                let _ = thread.update(cx, |thread, cx| thread.pick_option(&card_id, index, cx));
            })
            .into_any_element()
        })
    }

    fn actions(&self, content: &CardContent, picked: usize) -> Vec<AnyElement> {
        let actions = match self.card.kind {
            CardKind::Question => {
                let choose = content.options.get(picked).map(|option| {
                    let answer = CardAnswer::Reply {
                        text: option.label.clone(),
                    };
                    self.answer(tr!("Choisir cette option", "Choose this option"), Pill::Accent, answer)
                });
                vec![
                    choose,
                    self.open_session(tr!("Voir la session", "See the session"), Pill::Quiet),
                ]
            }
            CardKind::Plan => vec![
                Some(self.answer(tr!("Valider", "Approve"), Pill::Accent, CardAnswer::Approve)),
                self.open_session(tr!("Ouvrir le dossier", "Open the plan"), Pill::Quiet),
            ],
            CardKind::Block => vec![self.open_session(tr!("Voir la session", "See the session"), Pill::Accent)],
            CardKind::Confirmation => vec![
                Some(self.answer(tr!("Autoriser", "Allow"), Pill::Accent, CardAnswer::Approve)),
                // A launch is one of a kind: there is nothing to allow from now on.
                content.launch_id.is_none().then(|| {
                    self.answer(
                        tr!("Toujours, dans ce projet", "Always, in this project"),
                        Pill::Quiet,
                        CardAnswer::ApproveAlways,
                    )
                }),
                Some(self.answer(tr!("Refuser", "Refuse"), Pill::Quiet, CardAnswer::Refuse)),
            ],
            CardKind::Setting => vec![
                Some(self.answer(tr!("Accepter", "Accept"), Pill::Accent, CardAnswer::Approve)),
                Some(self.answer(tr!("Refuser", "Refuse"), Pill::Quiet, CardAnswer::Refuse)),
            ],
            CardKind::Progress | CardKind::Result | CardKind::Exploration => {
                vec![self.open_session(tr!("Voir la session", "See the session"), Pill::Quiet)]
            }
        };
        actions.into_iter().flatten().collect()
    }

    fn links(&self, content: &CardContent) -> Vec<AnyElement> {
        content
            .merge_requests
            .iter()
            .filter(|url| is_external_link(url))
            .enumerate()
            .map(|(index, url)| {
                let opened = url.clone();
                let label = if content.merge_requests.len() == 1 {
                    tr!("Ouvrir la MR", "Open the MR")
                } else {
                    tr!("Ouvrir la MR {}", "Open MR {}", index + 1)
                };
                let id = SharedString::from(format!("mr:{}:{index}", self.card.id));
                pill(id, label, Pill::Quiet, false, self.palette, move |_, _, cx| {
                    cx.open_url(&opened);
                })
                .into_any_element()
            })
            .collect()
    }

    /// What the card became: the answer of the master, or that it no longer waits.
    fn settled(&self) -> Div {
        let (name, text) = match (self.card.state, &self.card.answer) {
            (CardState::Answered, Some(answer)) => (
                IconName::Check,
                tr!("Votre réponse : {answer}", "Your answer: {answer}"),
            ),
            (CardState::Answered, None) => (IconName::Check, tr!("Répondu", "Answered")),
            _ => (
                IconName::Clock,
                tr!(
                    "Le travail a continué sans réponse",
                    "The work went on without an answer"
                ),
            ),
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_size(text::LABEL)
            .line_height(px(18.0))
            .text_color(self.palette.muted_foreground)
            .child(Icon::new(name).size(px(14.0)))
            .child(div().min_w_0().child(text))
    }
}

/// A card of the daemon, open or settled.
pub fn thread_card(
    card: &CardView,
    held: CardUse,
    store: &Entity<Store>,
    thread: &WeakEntity<Thread>,
    palette: &Palette,
    cx: &App,
) -> AnyElement {
    let drawing = Drawing {
        card,
        store,
        thread,
        palette,
        cx,
    };
    let content = &card.content;
    // What informs is never answered: it stays open for good.
    let is_open = card.state == CardState::Open;
    let picked = held.picked.unwrap_or_else(|| default_option(&content.options));
    let failure = store.read(cx).failure(
        &answer_key(&card.id),
        tr!(
            "La réponse n'est pas partie, réessayez.",
            "The answer was not sent, try again."
        ),
    );
    let head = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(text::PROSE)
                .line_height(px(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(content.title.clone()),
        )
        .when(is_open, |head| {
            head.children(content.body.as_ref().map(|body| drawing.text("body", body)))
        });
    if !is_open {
        return frame(palette)
            .px_5()
            .py_4()
            .gap(px(6.0))
            .child(head)
            .child(drawing.settled())
            .into_any_element();
    }
    let command = content.command.clone().map(|command| {
        div()
            .rounded(px(12.0))
            .bg(palette.bubble)
            .px_3()
            .py_2()
            .font_family(MONO_FONT)
            .text_size(px(12.5))
            .line_height(px(18.0))
            .child(command)
    });
    let advice = content.advice.clone().map(|advice| {
        div()
            .text_color(palette.subtle)
            .child(tr!("Mon conseil : {advice}", "My advice: {advice}"))
    });
    let mut actions = drawing.links(content);
    actions.extend(drawing.actions(content, picked));
    let has_options = !content.options.is_empty();
    frame(palette)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .px_5()
                .pt_4()
                .pb_4()
                .child(head)
                .children(drawing.sections(content, held.is_unfolded))
                .children(command)
                .when(has_options, |body| {
                    // The rows reach further than the text, so that their own padding lines them up with it.
                    body.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .mx(px(-12.0))
                            .children(drawing.options(content, picked)),
                    )
                })
                .children(advice)
                .children(failure.map(|failure| div().text_color(palette.blocked_text).child(failure)))
                .when(!actions.is_empty(), |body| {
                    body.child(div().flex().flex_wrap().gap_2().children(actions))
                }),
        )
        .into_any_element()
}

/// The disc of a step: checked, ringed with a dot, or empty.
pub fn step_mark(state: StepState, side: f32, palette: &Palette) -> Div {
    match state {
        StepState::Done | StepState::External => div()
            .flex()
            .flex_none()
            .size(px(side))
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(palette.accent)
            .child(
                Icon::new(IconName::Check)
                    .size(px(side * 0.55))
                    .color(gpui_kit::white()),
            ),
        StepState::Current => div()
            .flex()
            .flex_none()
            .size(px(side))
            .items_center()
            .justify_center()
            .rounded_full()
            .border_2()
            .border_color(palette.accent)
            .child(crate::ui::dot(side / 3.0, palette.accent)),
        StepState::Upcoming | StepState::Skipped => div()
            .flex_none()
            .size(px(side))
            .rounded_full()
            .border_2()
            .border_color(palette.border)
            .when(state == StepState::Skipped, |ring| ring.border_dashed()),
    }
}

/// Where a step stands, under its name.
pub fn step_note(step: &AgentStepView, elapsed: Option<&str>) -> String {
    let state = match step.state {
        StepState::Upcoming => tr!("À venir", "Upcoming"),
        StepState::Current => elapsed.map_or_else(
            || tr!("En cours", "In progress"),
            |elapsed| tr!("En cours, {elapsed}", "In progress, {elapsed}"),
        ),
        StepState::Done => tr!("Terminé", "Done"),
        StepState::Skipped => tr!("Retiré", "Removed"),
        StepState::External => tr!("Hors Atlas", "Outside Atlas"),
    };
    if step.pass > 1 {
        tr!("{state}, passe {}", "{state}, pass {}", step.pass)
    } else {
        state
    }
}

/// The steps shown side by side: around the current one when they are too many.
fn shown_steps(steps: &[AgentStepView]) -> &[AgentStepView] {
    if steps.len() <= MAX_STEPS {
        return steps;
    }
    let current = steps
        .iter()
        .position(|step| matches!(step.state, StepState::Current | StepState::Upcoming))
        .unwrap_or(steps.len() - 1);
    let start = current.saturating_sub(MAX_STEPS / 2).min(steps.len() - MAX_STEPS);
    &steps[start..start + MAX_STEPS]
}

/// The workflow of an agent, step by step, followed live.
pub fn progress_card(
    message_id: &str,
    agent: &Arc<AgentView>,
    store: &Entity<Store>,
    palette: &Palette,
    cx: &App,
) -> AnyElement {
    let now = store.read(cx).now;
    let elapsed = elapsed_label(agent, now);
    let steps = shown_steps(&agent.steps);
    let columns = steps.iter().enumerate().map(|(index, step)| {
        let is_last = index + 1 == steps.len();
        let is_past = matches!(step.state, StepState::Done | StepState::External);
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(10.0))
            .map(|column| if is_last { column.flex_none() } else { column.flex_1() })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(step_mark(step.state, 24.0, palette))
                    .when(!is_last, |line| {
                        line.child(div().flex_1().h(px(2.0)).mr_2().bg(if is_past {
                            palette.accent
                        } else {
                            palette.border
                        }))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .pr_2()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(step.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SMALL)
                            .text_color(palette.muted_foreground)
                            .child(step_note(step, elapsed.as_deref())),
                    ),
            )
    });
    let is_open = store.read(cx).factory.agent(&agent.id).is_some();
    let session = is_open.then(|| {
        let (store, agent_id) = (store.clone(), agent.id.clone());
        let id = SharedString::from(format!("progress:{message_id}"));
        let label = tr!("Voir la session", "See the session");
        footer(palette).child(pill(id, label, Pill::Quiet, false, palette, move |_, _, cx| {
            store.update(cx, |store, cx| store.open_agent(&agent_id, cx));
        }))
    });
    frame(palette)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .px_5()
                .pt_4()
                .pb_4()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(agent.title.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(text::LABEL)
                                .text_color(palette.subtle)
                                .child(agent.ticket_ref.clone()),
                        ),
                )
                .child(div().flex().children(columns)),
        )
        .children(session)
        .into_any_element()
}

/// The channels that wait for the master, followed live in the main thread.
pub fn waiting_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Option<AnyElement> {
    let factory = &store.read(cx).factory;
    let count = factory.waiting_channels().count();
    let rows: Vec<_> = factory
        .waiting_channels()
        .enumerate()
        .map(|(index, channel)| {
            let asked = factory.open_card(&channel.id).map(|card| card.content.title.clone());
            let row = waiting_row(channel, asked, store, palette);
            // The card clips its rows to a rectangle: the last one follows the corners itself.
            row.when(index + 1 == count, |row| row.rounded_b(FRAME_INNER_RADIUS))
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    let title = div()
        .px_4()
        .pt(px(14.0))
        .pb_3()
        .font_weight(FontWeight::SEMIBOLD)
        .child(tr!("Vous attend", "Waiting for you"));
    Some(frame(palette).child(title).children(rows).into_any_element())
}

fn waiting_row(
    channel: &Arc<ChannelView>,
    asked: Option<String>,
    store: &Entity<Store>,
    palette: &Palette,
) -> Stateful<Div> {
    let (store, id, hover) = (store.clone(), channel.id.clone(), palette.bubble);
    let title = channel_text::title(channel);
    div()
        .id(SharedString::from(format!("waiting:{id}")))
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .py_3()
        .border_t_1()
        .border_color(palette.line)
        .cursor_pointer()
        .keyboard_stop(palette)
        .aria_label(title.clone())
        .hover(move |style| style.bg(hover))
        .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_channel(&id, cx)))
        .child(disc(channel_text::icon(channel), 32.0, palette.bubble, palette.subtle))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .text_size(text::LABEL)
                        .line_height(px(18.0))
                        .child(
                            div()
                                .flex_none()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(channel_text::tone(channel.state, palette))
                                .child(channel_text::state(channel)),
                        )
                        .children(
                            asked
                                .or_else(|| channel.summary.clone())
                                .map(|asked| div().min_w_0().truncate().text_color(palette.subtle).child(asked)),
                        ),
                ),
        )
        .child(Icon::new(IconName::CaretRight).color(palette.muted_foreground))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflow::tests::step;

    #[test]
    fn a_long_workflow_shows_the_steps_around_the_current_one() {
        let steps: Vec<_> = (0..10)
            .map(|index| {
                let state = match index {
                    0..7 => "done",
                    7 => "current",
                    _ => "upcoming",
                };
                step(&format!("s{index}"), "code", state, 1)
            })
            .collect();
        let shown: Vec<_> = shown_steps(&steps).iter().map(|step| step.id.as_str()).collect();
        assert_eq!(shown, ["s4", "s5", "s6", "s7", "s8", "s9"]);
        assert_eq!(shown_steps(&steps[..3]).len(), 3);
    }

    #[test]
    fn the_advised_option_is_picked_until_the_master_picks() {
        let option = |is_advised| CardOption {
            label: "one".to_owned(),
            detail: None,
            is_advised,
        };
        assert_eq!(default_option(&[option(false), option(true)]), 1);
        assert_eq!(default_option(&[option(false), option(false)]), 0);
    }
}
