// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cards the user answers in a thread, the progress of an agent, and the channels that wait for him.

mod report;

use std::sync::Arc;

use adret::components::text_input::TextInput;
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, Role,
    SharedString, Stateful, StatefulInteractiveElement, Styled, WeakEntity, div, prelude::FluentBuilder, px,
};

use crate::channel_text;
use crate::markdown::{is_external_link, markdown, plain_text};
use crate::model::{
    AgentStatus, AgentStepView, AgentView, CardAnswerInput, CardContent, CardKind, CardOption, CardState, CardView,
    ChannelView, StepField, StepState,
};
use crate::recap::field_title;
use crate::store::Store;
use crate::text_menu;
use crate::theme::{MONO_FONT, Palette, text};
use crate::thread::Thread;
use crate::ui::{KeyboardStop as _, Pill, bare_pill, call_pill, disc, dot, link, pill, pulsing_dot, tip};
use crate::workflow::elapsed_label;

pub const CARD_WIDTH: f32 = 600.0;
/// Enlarged: as wide as the field under the thread.
pub const ZOOMED_WIDTH: f32 = crate::thread::COLUMN_WIDTH;
/// The corners of what lies against the outline of a card, inside it.
pub const FRAME_INNER_RADIUS: Pixels = px(19.0);
/// What is shown of a long text before the user unfolds it.
pub const FOLDED_HEIGHT: f32 = 220.0;
/// Past that many characters a text is folded.
pub const LONG_TEXT: usize = 500;
/// A content to copy is there to be read: more of it is shown before it folds.
const CONTENT_HEIGHT: f32 = 380.0;
const LONG_CONTENT: usize = 1400;
const LONG_CONTENT_LINES: usize = 18;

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

/// What the thread keeps of a card.
#[derive(Clone, Default)]
pub struct CardUse {
    pub picked: Option<usize>,
    pub is_unfolded: bool,
    /// Whether its content was copied a moment ago.
    pub is_copied: bool,
    /// Where the user writes what to change of a plan.
    pub changes: Option<Entity<TextInput>>,
    /// Whether it is drawn enlarged, whole and wide.
    pub is_zoomed: bool,
}

/// One line of a list of a plan: its name, then what is said of it.
#[derive(Debug, PartialEq, Eq)]
struct PlanLine {
    name: String,
    detail: Option<String>,
}

/// The items of a list, each cut at `separator`; none when the text is not only a list.
fn plan_lines(text: &str, separator: &str) -> Option<Vec<PlanLine>> {
    let mut items: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let numbered = line
            .split_once(". ")
            .filter(|(number, _)| number.parse::<u32>().is_ok())
            .map(|(_, item)| item);
        match line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).or(numbered) {
            Some(item) => items.push(item.to_owned()),
            None => {
                let item = items.last_mut()?;
                item.push(' ');
                item.push_str(line);
            }
        }
    }
    let line = |item: String| {
        let plain = |text: &str| text.replace("**", "").trim().to_owned();
        match item.split_once(separator) {
            Some((name, detail)) => PlanLine {
                name: plain(name),
                detail: Some(plain(detail)),
            },
            None => PlanLine {
                name: plain(&item),
                detail: None,
            },
        }
    };
    (!items.is_empty()).then(|| items.into_iter().map(line).collect())
}

/// A text between the fences of a block of code, longer than any it holds.
fn fenced(text: &str, language: &str) -> String {
    let longest = text
        .split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}{language}\n{}\n{fence}", text.trim_end_matches('\n'))
}

/// The option shown as picked until the user picks one: the advised one, else the first.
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
    is_zoomed: bool,
    cx: &'a App,
}

impl Drawing<'_> {
    fn frame(&self) -> Div {
        frame(self.palette).when(self.is_zoomed, |card| card.max_w(px(ZOOMED_WIDTH)))
    }

    /// Names a text of the card: it keeps its own in the thread and enlarged.
    fn text_id(&self, part: &str) -> String {
        let place = if self.is_zoomed { "zoomed-card" } else { "card" };
        format!("{place}:{}:{part}", self.card.id)
    }

    fn answer(&self, label: String, look: Pill, answer: CardAnswerInput) -> AnyElement {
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

    fn ask_changes(&self) -> AnyElement {
        let (thread, card_id) = (self.thread.clone(), self.card.id.clone());
        let id = SharedString::from(format!("changes:{card_id}"));
        let label = tr!("Demander un changement", "Ask for a change");
        pill(id, label, Pill::Quiet, false, self.palette, move |_, window, cx| {
            let _ = thread.update(cx, |thread, cx| thread.ask_changes(&card_id, window, cx));
        })
        .into_any_element()
    }

    fn text(&self, part: &str, text: &str) -> Div {
        let factory = &self.store.read(self.cx).factory;
        markdown(self.text_id(part), text, &factory.agents, &factory.projects, self.store)
            .text_size(text::BODY)
            .line_height(px(20.0))
            .text_color(self.palette.subtle)
    }

    /// The link that shows the rest of a card, named by `closed`, or folds it back. An enlarged
    /// card is whole.
    fn unfold(&self, is_unfolded: bool, closed: String) -> Option<Div> {
        if self.is_zoomed {
            return None;
        }
        let (thread, card_id) = (self.thread.clone(), self.card.id.clone());
        let link = div()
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
                closed
            });
        Some(div().flex().child(link))
    }

    /// A part of a card under its title.
    fn part(&self, section: &StepField, has_title: bool) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .when(has_title, |part| {
                part.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(field_title(&section.name)),
                )
            })
            .child(self.text(&section.name, &section.text))
    }

    /// The steps of a plan, numbered along a line.
    fn plan_steps(&self, steps: &[PlanLine]) -> Div {
        let palette = self.palette;
        let last = steps.len().saturating_sub(1);
        let rows = steps.iter().enumerate().map(|(index, step)| {
            let number = div()
                .flex()
                .flex_none()
                .size(px(24.0))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(palette.accent_wash)
                .text_size(text::SMALL)
                .font_weight(FontWeight::BOLD)
                .text_color(palette.accent_text)
                .child((index + 1).to_string());
            div()
                .flex()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_col()
                        .items_center()
                        .child(number)
                        .when(index < last, |line| {
                            line.child(div().w(px(2.0)).flex_1().min_h(px(8.0)).bg(palette.accent_wash))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .pt(px(2.0))
                        .when(index < last, |words| words.pb_3())
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(step.name.clone()))
                        .children(step.detail.clone().map(|detail| {
                            div()
                                .text_size(text::LABEL)
                                .line_height(px(18.0))
                                .text_color(palette.subtle)
                                .child(detail)
                        })),
                )
        });
        div().flex().flex_col().children(rows)
    }

    /// What Atlas settled for the user in a plan, each choice with its answer.
    fn plan_choices(&self, choices: &[PlanLine]) -> Div {
        let palette = self.palette;
        let rows = choices.iter().map(|choice| {
            div()
                .flex()
                .flex_col()
                .child(div().text_color(palette.subtle).child(choice.name.clone()))
                .children(choice.detail.clone().map(|answer| {
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div().flex().flex_none().h(px(20.0)).items_center().child(
                                Icon::new(IconName::ArrowRight)
                                    .size(px(14.0))
                                    .color(palette.accent_text),
                            ),
                        )
                        .child(div().min_w_0().font_weight(FontWeight::MEDIUM).child(answer))
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .rounded(px(14.0))
            .bg(palette.bubble)
            .px_4()
            .py_3()
            .child(
                div()
                    .text_size(text::SMALL)
                    .line_height(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.muted_foreground)
                    .child(tr!(
                        "Mes choix, à corriger si besoin",
                        "My choices, correct them if need be"
                    )),
            )
            .children(rows)
    }

    /// A plan drawn to be read at a glance, with the name of what it leaves out when folded; none when
    /// its steps are not written as a list.
    fn plan(&self, content: &CardContent, is_unfolded: bool) -> Option<(Div, Option<String>)> {
        let named = |name: &str| content.sections.iter().find(|section| section.name == name);
        let steps = plan_lines(&named("steps")?.text, " : ").or_else(|| plan_lines(&named("steps")?.text, ": "))?;
        let choices = named("choices").and_then(|section| plan_lines(&section.text, "->"));
        let is_drawn =
            |section: &&StepField| section.name == "steps" || (section.name == "choices" && choices.is_some());
        let others: Vec<_> = content.sections.iter().filter(|section| !is_drawn(section)).collect();
        let names: Vec<_> = others.iter().map(|section| field_title(&section.name)).collect();
        let names = names.join(", ").to_lowercase();
        let plan = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.plan_steps(&steps))
            .children(choices.as_ref().map(|choices| self.plan_choices(choices)))
            .when(is_unfolded, |plan| {
                plan.children(others.iter().map(|section| self.part(section, true)))
            });
        let closed = (!others.is_empty()).then(|| tr!("Voir le détail : {names}", "See the details: {names}"));
        Some((plan, closed))
    }

    /// Something written for the user to take elsewhere: shown exactly as it is copied.
    fn content(&self, content: &CardContent, held: &CardUse) -> Div {
        let palette = self.palette;
        let body = content.body.clone().unwrap_or_default();
        let id = self.text_id("content");
        let shown = match &content.language {
            Some(language) => markdown(id, &fenced(&body, language), &[], &[], self.store),
            None => plain_text(id, &body, &[], &[], self.store)
                .rounded(px(14.0))
                .bg(palette.bubble)
                .px_4()
                .py_3()
                .text_size(text::BODY),
        };
        let is_long = body.lines().count() > LONG_CONTENT_LINES || body.chars().count() > LONG_CONTENT;
        let is_folded = is_long && !held.is_unfolded;
        let (name, label) = if held.is_copied {
            (IconName::Check, tr!("Copié", "Copied"))
        } else {
            (IconName::Copy, tr!("Copier", "Copy"))
        };
        let (thread, card_id) = (self.thread.clone(), self.card.id.clone());
        let look = if held.is_copied { Pill::Quiet } else { Pill::Accent };
        let copy = bare_pill(
            SharedString::from(format!("copy-content:{card_id}")),
            label.clone(),
            look,
            false,
            palette,
            move |_, _, cx| {
                let _ = thread.update(cx, |thread, cx| thread.copy(&card_id, body.clone(), cx));
            },
        )
        .child(Icon::new(name).size(px(14.0)).color(if held.is_copied {
            palette.foreground
        } else {
            gpui_kit::white()
        }))
        .child(label);
        let head = div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(text::PROSE)
                    .line_height(px(22.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(content.title.clone()),
            )
            .child(copy);
        self.frame()
            .gap_3()
            .px_5()
            .py_4()
            .child(head)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .when(is_folded, |text| text.max_h(px(CONTENT_HEIGHT)).overflow_hidden())
                    .child(shown),
            )
            .when(is_long, |card| {
                let closed = tr!("Tout afficher", "Show it all");
                card.children(self.unfold(held.is_unfolded, closed))
            })
    }

    /// Where the user writes what to change of a plan, once he asked to.
    fn changes(&self, field: &Entity<TextInput>) -> Div {
        let act = |id: &'static str, label: String, look, act: fn(&mut Thread, &str, &mut Context<Thread>)| {
            let (thread, card_id) = (self.thread.clone(), self.card.id.clone());
            pill(id, label, look, false, self.palette, move |_, _, cx| {
                let _ = thread.update(cx, |thread, cx| act(thread, &card_id, cx));
            })
        };
        div().flex().flex_col().gap_2().child(text_menu::field(field)).child(
            div()
                .flex()
                .gap_2()
                .child(act(
                    "send-changes",
                    tr!("Envoyer", "Send"),
                    Pill::Accent,
                    Thread::send_changes,
                ))
                .child(act(
                    "drop-changes",
                    tr!("Annuler", "Cancel"),
                    Pill::Quiet,
                    Thread::drop_changes,
                )),
        )
    }

    /// What the card explains, with the name of what it leaves out when folded.
    fn sections(&self, content: &CardContent, is_unfolded: bool) -> Option<(Div, Option<String>)> {
        // The first part is what he decides on; the others are named, and one click away.
        let (first, others) = content.sections.split_first()?;
        let is_long = first.text.chars().count() > LONG_TEXT;
        let shown = if is_unfolded {
            content.sections.as_slice()
        } else {
            std::slice::from_ref(first)
        };
        let has_titles = shown.len() > 1;
        let parts = shown.iter().map(|section| self.part(section, has_titles));
        let names: Vec<_> = others.iter().map(|section| field_title(&section.name)).collect();
        let closed = (is_long || !others.is_empty()).then(|| {
            if names.is_empty() {
                tr!("Tout lire", "Read it all")
            } else {
                let names = names.join(", ").to_lowercase();
                tr!("Voir le détail : {names}", "See the details: {names}")
            }
        });
        let shown = div()
            .flex()
            .flex_col()
            .w_full()
            .gap_3()
            .when(is_long && !is_unfolded, |column| {
                column.max_h(px(FOLDED_HEIGHT)).overflow_hidden()
            })
            .children(parts);
        Some((shown, closed))
    }

    /// What there is to read before deciding.
    fn details(&self, content: &CardContent, is_unfolded: bool) -> Option<(Div, Option<String>)> {
        let plan = (self.card.kind == CardKind::Plan)
            .then(|| self.plan(content, is_unfolded))
            .flatten();
        plan.or_else(|| self.sections(content, is_unfolded))
    }

    fn command(&self, content: &CardContent) -> Option<Div> {
        content.command.clone().map(|command| {
            div()
                .rounded(px(12.0))
                .bg(self.palette.bubble)
                .px_3()
                .py_2()
                .font_family(MONO_FONT)
                .text_size(px(12.5))
                .line_height(px(18.0))
                .child(command)
        })
    }

    /// A card that waits for nothing any more: what became of it, and what it said on demand.
    fn closed(&self, content: &CardContent, title: Div, is_unfolded: bool) -> AnyElement {
        let has_more = content.body.is_some() || content.command.is_some() || !content.sections.is_empty();
        let whole = (has_more && is_unfolded).then(|| {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .pt_1()
                .children(content.body.as_ref().map(|body| self.text("body", body)))
                .children(self.details(content, true).map(|(shown, _)| shown))
                .children(self.command(content))
        });
        let more = has_more.then(|| {
            let closed = if self.card.kind == CardKind::Plan {
                tr!("Revoir le dossier", "Read the plan again")
            } else {
                tr!("Revoir la demande", "Read the request again")
            };
            self.unfold(is_unfolded, closed)
        });
        self.frame()
            .px_5()
            .py_4()
            .gap(px(6.0))
            .child(title)
            .child(self.settled())
            .children(whole)
            .children(more.flatten())
            .into_any_element()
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
                    let answer = CardAnswerInput::Reply {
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
                Some(self.answer(tr!("Valider", "Approve"), Pill::Accent, CardAnswerInput::Approve)),
                Some(self.ask_changes()),
            ],
            // Drawn apart, with their own actions.
            CardKind::Content | CardKind::Report => Vec::new(),
            CardKind::Block => vec![self.open_session(tr!("Voir la session", "See the session"), Pill::Accent)],
            CardKind::Confirmation => vec![
                Some(self.answer(tr!("Autoriser", "Allow"), Pill::Accent, CardAnswerInput::Approve)),
                // A launch is one of a kind: there is nothing to allow from now on.
                content.launch_id.is_none().then(|| {
                    self.answer(
                        tr!("Toujours, dans ce projet", "Always, in this project"),
                        Pill::Quiet,
                        CardAnswerInput::ApproveAlways,
                    )
                }),
                Some(self.answer(tr!("Refuser", "Refuse"), Pill::Quiet, CardAnswerInput::Refuse)),
            ],
            CardKind::Setting => vec![
                Some(self.answer(tr!("Accepter", "Accept"), Pill::Accent, CardAnswerInput::Approve)),
                Some(self.answer(tr!("Refuser", "Refuse"), Pill::Quiet, CardAnswerInput::Refuse)),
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
                let (store, opened) = (self.store.clone(), url.clone());
                let label = if content.merge_requests.len() == 1 {
                    tr!("Ouvrir la MR", "Open the MR")
                } else {
                    tr!("Ouvrir la MR {}", "Open MR {}", index + 1)
                };
                let id = SharedString::from(format!("mr:{}:{index}", self.card.id));
                pill(id, label, Pill::Quiet, false, self.palette, move |_, _, cx| {
                    store.update(cx, |store, cx| store.open_link(&opened, cx));
                })
                .into_any_element()
            })
            .collect()
    }

    fn failure(&self) -> Option<String> {
        let words = tr!(
            "La réponse n'est pas partie, réessayez.",
            "The answer was not sent, try again."
        );
        self.store.read(self.cx).failure(&answer_key(&self.card.id), words)
    }

    /// What the card became: the answer of the user, or that it no longer waits.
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
    mut held: CardUse,
    store: &Entity<Store>,
    thread: &WeakEntity<Thread>,
    palette: &Palette,
    cx: &App,
) -> AnyElement {
    held.is_unfolded |= held.is_zoomed;
    let drawing = Drawing {
        card,
        store,
        thread,
        palette,
        is_zoomed: held.is_zoomed,
        cx,
    };
    let content = &card.content;
    // What informs is never answered: it stays open for good.
    let is_open = card.state == CardState::Open;
    if card.kind == CardKind::Content {
        return drawing.content(content, &held).into_any_element();
    }
    let picked = held.picked.unwrap_or_else(|| default_option(&content.options));
    let failure = drawing.failure();
    if let Some(board) = &content.board {
        return drawing.report(board, picked, &held, failure);
    }
    let title = div()
        .text_size(text::PROSE)
        .line_height(px(22.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(content.title.clone());
    if !is_open {
        return drawing.closed(content, title, held.is_unfolded);
    }
    let head = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(title)
        .children(content.body.as_ref().map(|body| drawing.text("body", body)));
    let advice = content.advice.clone().map(|advice| {
        div()
            .text_color(palette.subtle)
            .child(tr!("Mon conseil : {advice}", "My advice: {advice}"))
    });
    let mut actions = drawing.links(content);
    if held.changes.is_none() {
        actions.extend(drawing.actions(content, picked));
    }
    let has_options = !content.options.is_empty();
    let (details, closed) = drawing.details(content, held.is_unfolded).unzip();
    let more = closed
        .flatten()
        .and_then(|closed| drawing.unfold(held.is_unfolded, closed));
    drawing
        .frame()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .px_5()
                .pt_4()
                .pb_4()
                .child(head)
                .children(details)
                .children(more)
                .children(drawing.command(content))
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
                .children(held.changes.as_ref().map(|field| drawing.changes(field)))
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

/// Where an agent stands in its workflow: "Code, step 3 of 5, 12 min".
pub fn progress_text(agent: &AgentView, elapsed: Option<&str>) -> String {
    let kept: Vec<_> = agent
        .steps
        .iter()
        .filter(|step| step.state != StepState::Skipped)
        .collect();
    let count = kept.len();
    let place = kept
        .iter()
        .position(|step| step.state == StepState::Current)
        .map(|index| {
            let (name, number) = (&kept[index].name, index + 1);
            tr!("{name}, étape {number} sur {count}", "{name}, step {number} of {count}")
        });
    let parts = [place, elapsed.map(str::to_owned)];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// The mark of an agent: a dot that pulses only while it is at work, a check once it is done.
pub fn agent_dot(status: AgentStatus, palette: &Palette) -> AnyElement {
    match status {
        AgentStatus::Working => pulsing_dot(8.0, palette.working),
        AgentStatus::Waiting | AgentStatus::Blocked => dot(8.0, palette.tone(status)).into_any_element(),
        AgentStatus::Done => Icon::new(IconName::Check)
            .size(px(14.0))
            .color(palette.muted_foreground)
            .into_any_element(),
    }
}

/// What an agent that is not at work is told by, in the colour of its state.
pub fn agent_state(status: AgentStatus, palette: &Palette) -> Option<Div> {
    let label = match status {
        AgentStatus::Working => return None,
        AgentStatus::Waiting => tr!("Vous attend", "Waits for you"),
        AgentStatus::Blocked => tr!("Bloqué", "Blocked"),
        AgentStatus::Done => tr!("Terminé", "Done"),
    };
    let state = div().flex_none().font_weight(FontWeight::MEDIUM);
    Some(state.text_color(palette.tone_text(status)).child(label))
}

/// The steps of an agent as segments side by side, each named under the pointer.
pub fn step_bar(agent: &AgentView, palette: &Palette) -> Div {
    let segments = agent
        .steps
        .iter()
        .filter(|step| step.state != StepState::Skipped)
        .enumerate()
        .map(|(index, step)| {
            div()
                .id(SharedString::from(format!("segment:{}:{index}", agent.id)))
                .h(px(4.0))
                .flex_1()
                .min_w_0()
                .rounded(px(2.0))
                .tooltip(tip(format!("{}: {}", step.name, step_note(step, None))))
                .bg(match step.state {
                    StepState::Done | StepState::External => palette.accent,
                    StepState::Current => palette.accent.opacity(0.45),
                    StepState::Upcoming | StepState::Skipped => palette.selected,
                })
        });
    div().flex().gap(px(3.0)).children(segments)
}

/// The progress of an agent in two lines, that stays in sight above the field while it is at work.
pub fn progress_row(agent: &Arc<AgentView>, store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    let elapsed = elapsed_label(agent, store.read(cx).now);
    let progress = progress_text(agent, elapsed.as_deref());
    let (handle, agent_id) = (store.clone(), agent.id.clone());
    let session = link(format!("progress:{}", agent.id), "Session".to_owned(), palette)
        .on_click(move |_, _, cx| handle.update(cx, |store, cx| store.open_agent(&agent_id, cx)));
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(text::LABEL)
                .line_height(px(18.0))
                .child(agent_dot(agent.status, palette))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(agent.title.clone()),
                )
                .children(agent_state(agent.status, palette))
                .child(div().flex_none().text_color(palette.muted_foreground).child(progress))
                .child(session),
        )
        .child(step_bar(agent, palette))
}

/// The channels that wait for the user, followed live in the main thread.
pub fn waiting_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Option<AnyElement> {
    let factory = &store.read(cx).factory;
    let count = factory.waiting_channels().count();
    let rows: Vec<_> = factory
        .waiting_channels()
        .enumerate()
        .map(|(index, channel)| {
            let asked = factory
                .open_cards(&channel.id)
                .next()
                .map(|card| card.content.title.clone());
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
    use serde_json::json;

    use super::*;
    use crate::factory::tests::agent;
    use crate::workflow::tests::step;

    #[test]
    fn progress_counts_only_the_steps_the_agent_goes_through() {
        let _english = atlas_i18n::scoped(atlas_i18n::Language::En);
        let mut agent = agent("a", json!({}));
        agent.steps = vec![
            step("s1", "plan", "done", 1),
            step("s2", "design", "skipped", 1),
            step("s3", "code", "current", 1),
            step("s4", "review", "upcoming", 1),
        ];
        assert_eq!(progress_text(&agent, Some("12 min")), "code, step 2 of 3, 12 min");
        agent.steps.truncate(1);
        assert_eq!(progress_text(&agent, None), "");
    }

    #[test]
    fn a_plan_is_cut_into_its_steps_and_choices() {
        let line = |name: &str, detail: Option<&str>| PlanLine {
            name: name.to_owned(),
            detail: detail.map(str::to_owned),
        };
        assert_eq!(
            plan_lines("- **Read the cart** : once per page,\n  not per line\n2. Check", " : "),
            Some(vec![
                line("Read the cart", Some("once per page, not per line")),
                line("Check", None)
            ])
        );
        assert_eq!(
            plan_lines("- Old carts? -> kept", "->"),
            Some(vec![line("Old carts?", Some("kept"))])
        );
        // A plan written another way is shown as it is.
        assert_eq!(plan_lines("First we read the cart.\n- then", " : "), None);
        assert_eq!(plan_lines("", " : "), None);
    }

    #[test]
    fn a_content_never_closes_its_own_fence() {
        assert_eq!(fenced("a = 1\n", "rust"), "```rust\na = 1\n```");
        assert_eq!(fenced("```\nx\n```", "markdown"), "````markdown\n```\nx\n```\n````");
    }

    #[test]
    fn the_advised_option_is_picked_until_the_user_picks() {
        let option = |is_advised| CardOption {
            label: "one".to_owned(),
            detail: None,
            is_advised,
        };
        assert_eq!(default_option(&[option(false), option(true)]), 1);
        assert_eq!(default_option(&[option(false), option(false)]), 0);
    }
}
