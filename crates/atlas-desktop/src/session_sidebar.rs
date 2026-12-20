// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The column of a session: who the agent is, then its workflow, merge requests, code and usage in folding sections.

use std::sync::Arc;
use std::time::Duration;

use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::format;
use crate::icons::{self, icon};
use crate::markdown::is_external_link;
use crate::merge_requests;
use crate::model::{
    AgentStatus, AgentStepView, AgentView, MergeRequestState, MergeRequestView, PipelineState, StepState,
};
use crate::preferences::Preferences;
use crate::recap::{feedback_loop_line, pipeline_dot};
use crate::session_view::SessionView;
use crate::sticky::{StickySection, sticky_section};
use crate::theme::{MONO_FONT, Palette};
use crate::ui::{KeyboardStop as _, dot, icon_button, pulsing_dot, recap_row, tip};
use crate::workflow::{RowItem, WorkflowLoop, active_ms, elapsed_label, group_loops, weighted_tokens};

const COPIED_NOTICE: Duration = Duration::from_millis(1500);
/// Below this many steps done, folding them would hide more than it saves.
const FOLD_THRESHOLD: usize = 3;
const NODE_SIDE: f32 = 18.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemState {
    Done,
    Current,
    Upcoming,
}

fn step_state(state: StepState) -> ItemState {
    match state {
        StepState::Current => ItemState::Current,
        StepState::Upcoming => ItemState::Upcoming,
        StepState::Done | StepState::Skipped | StepState::External => ItemState::Done,
    }
}

fn loop_steps<'a>(found: &WorkflowLoop<'a>) -> Vec<&'a AgentStepView> {
    found
        .iterations
        .iter()
        .flat_map(|iteration| std::iter::once(iteration.pass).chain(iteration.fixes.iter().copied()))
        .collect()
}

fn item_steps<'a>(item: &RowItem<'a>) -> Vec<&'a AgentStepView> {
    match item {
        RowItem::Step(step) => vec![step],
        RowItem::Loop(found) => loop_steps(found),
    }
}

fn item_state(item: &RowItem<'_>) -> ItemState {
    let states: Vec<_> = item_steps(item).iter().map(|step| step_state(step.state)).collect();
    if states.contains(&ItemState::Current) {
        ItemState::Current
    } else if states.contains(&ItemState::Upcoming) {
        ItemState::Upcoming
    } else {
        ItemState::Done
    }
}

/// How many items done before the current one fold into a single line.
fn folded_count(states: &[ItemState]) -> usize {
    let current = states
        .iter()
        .position(|state| *state == ItemState::Current)
        .unwrap_or(0);
    let is_all_done = states[..current].iter().all(|state| *state == ItemState::Done);
    if current >= FOLD_THRESHOLD && is_all_done {
        current
    } else {
        0
    }
}

/// What tells an agent in this state: the tint, the border and the accent of its card.
fn tone(status: AgentStatus, palette: &Palette) -> (Hsla, Hsla, Hsla) {
    match status {
        AgentStatus::Working => (
            palette.working.opacity(0.1),
            palette.working.opacity(0.3),
            palette.working,
        ),
        AgentStatus::Waiting => (
            palette.waiting.opacity(0.1),
            palette.waiting_border,
            palette.waiting_text,
        ),
        AgentStatus::Blocked => (
            palette.blocked.opacity(0.1),
            palette.blocked_border,
            palette.blocked_text,
        ),
        AgentStatus::Done => (palette.card, palette.border, palette.muted_foreground),
    }
}

fn status_pill(agent: &AgentView, now: chrono::DateTime<chrono::Utc>, palette: &Palette) -> Stateful<Div> {
    let (ground, border, _) = tone(agent.status, palette);
    let label = match agent.status {
        AgentStatus::Working => tr!("Au travail", "Working"),
        AgentStatus::Waiting => tr!("Vous attend", "Waiting for you"),
        AgentStatus::Blocked => tr!("Bloqué", "Blocked"),
        AgentStatus::Done => tr!("Terminé", "Done"),
    };
    div()
        .id("status")
        .flex()
        .flex_none()
        .self_start()
        .h(px(28.0))
        .items_center()
        .gap_2()
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(ground)
        .px(px(10.0))
        .text_size(px(12.5))
        .when_some(agent.status_reason.clone(), |pill, reason| pill.tooltip(tip(reason)))
        .child(match agent.status {
            AgentStatus::Done => icon(icons::CHECK, 14.0).into_any_element(),
            AgentStatus::Working => pulsing_dot(7.0, palette.working),
            AgentStatus::Waiting | AgentStatus::Blocked => dot(7.0, palette.tone(agent.status)).into_any_element(),
        })
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.tone_text(agent.status))
                .child(label),
        )
        .children(elapsed_label(agent, now).map(|elapsed| div().text_color(palette.muted_foreground).child(elapsed)))
}

fn node(state: ItemState, status: AgentStatus, is_skipped: bool, palette: &Palette) -> Div {
    let circle = div()
        .flex()
        .flex_none()
        .size(px(NODE_SIDE))
        .items_center()
        .justify_center()
        .rounded_full();
    if state == ItemState::Current {
        let center = if status == AgentStatus::Working {
            pulsing_dot(6.0, palette.background)
        } else {
            dot(6.0, palette.background).into_any_element()
        };
        return circle.bg(palette.tone(status)).child(center);
    }
    let ring = circle.border(px(1.5)).border_color(palette.slot);
    if is_skipped {
        ring.border_dashed()
    } else if state == ItemState::Done {
        ring.bg(palette.secondary)
            .text_color(palette.subtle)
            .child(icon(icons::CHECK, 10.0))
    } else {
        ring
    }
}

/// One entry of the timeline, with the line down to the next one.
fn entry(is_last: bool, palette: &Palette) -> Div {
    div().relative().pb_3().when(!is_last, |entry| {
        entry.child(
            div()
                .absolute()
                .left(px(8.25))
                .top(px(22.0))
                .bottom_0()
                .w(px(1.5))
                .bg(palette.line),
        )
    })
}

fn current_step_card(
    agent: &AgentView,
    step: &AgentStepView,
    label: String,
    now: chrono::DateTime<chrono::Utc>,
    palette: &Palette,
) -> Div {
    let (ground, border, accent) = tone(agent.status, palette);
    let model = match &step.effort {
        Some(effort) => format!("{}, {effort}", step.model),
        None => step.model.clone(),
    };
    let reason = agent
        .status_reason
        .clone()
        .filter(|_| agent.status != AgentStatus::Working);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .my(px(-4.0))
        .gap(px(6.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(border)
        .bg(ground)
        .px(px(10.0))
        .py_2()
        .text_size(px(12.0))
        .child(
            div()
                .flex()
                .items_baseline()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .children(elapsed_label(agent, now).map(|elapsed| div().flex_none().text_color(accent).child(elapsed))),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .gap_3()
                .child(div().text_color(palette.muted_foreground).child(tr!("Modèle", "Model")))
                .child(model),
        )
        .children(reason.map(|reason| div().text_color(accent).child(reason)))
}

/// What a closed step took, in a few words.
fn step_details(step: &AgentStepView) -> String {
    let findings = step.findings.map(|count| {
        if count > 1 {
            tr!("{count} problèmes", "{count} problems")
        } else {
            tr!("{count} problème", "{count} problem")
        }
    });
    let calls = step.tool_calls.map(|count| {
        let count = format::grouped(count.into());
        tr!("{count} appels", "{count} calls")
    });
    [findings, Some(step.model.clone()), calls]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

fn merge_request_line(request: &MergeRequestView, index: usize, palette: &Palette) -> Stateful<Div> {
    let hover = palette.secondary.opacity(0.6);
    let url = request.url.clone();
    let state = request.state.filter(|state| *state != MergeRequestState::Open);
    let is_failed = request.pipeline == Some(PipelineState::Failed);
    div()
        .id(("merge-request", index))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .rounded(px(8.0))
        .px(px(10.0))
        .py_2()
        .text_size(px(12.0))
        .hover(move |style| style.bg(hover))
        .when_some(request.title.clone(), |line, title| line.tooltip(tip(title)))
        .when(is_external_link(&request.url), |line| {
            line.cursor_pointer()
                .keyboard_stop(palette)
                .on_click(move |_, _, cx| cx.open_url(&url))
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(MONO_FONT)
                        .text_size(px(12.5))
                        .child(merge_requests::reference(request)),
                )
                .children(request.pipeline.map(|pipeline| {
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.0))
                        .text_color(if is_failed {
                            palette.blocked_text
                        } else {
                            palette.muted_foreground
                        })
                        .child(pipeline_dot(pipeline, 8.0, palette))
                        .child(
                            state.map_or_else(|| merge_requests::pipeline_label(pipeline), merge_requests::state_label),
                        )
                })),
        )
        .child(
            div()
                .truncate()
                .text_color(if request.pending_threads > 0 {
                    palette.waiting_text
                } else {
                    palette.muted_foreground
                })
                .child(merge_requests::progress(request)),
        )
        .children(request.read_error.clone().map(|error| {
            div()
                .text_color(palette.blocked_text)
                .child(tr!("Lecture impossible : {error}", "Cannot be read: {error}"))
        }))
}

/// A titled part of the column that folds to its header, which still says what it holds.
fn section(
    title: String,
    summary: impl IntoElement,
    is_open: bool,
    palette: &Palette,
    on_toggle: impl Fn(&mut App) + 'static,
    body: impl IntoElement,
) -> StickySection {
    let hover = palette.background.blend(palette.secondary.opacity(0.5));
    let chevron = if is_open {
        icons::CHEVRON_DOWN
    } else {
        icons::CHEVRON_RIGHT
    };
    let header = div()
        .id(SharedString::from(format!("section:{title}")))
        .flex()
        .min_h(px(45.0))
        .items_center()
        .gap_2()
        .border_t_1()
        .border_color(palette.line)
        .bg(palette.background)
        .px_5()
        .text_size(px(12.5))
        .cursor_pointer()
        .block_mouse_except_scroll()
        .keyboard_stop(palette)
        .aria_expanded(is_open)
        .hover(move |style| style.bg(hover))
        .on_click(move |_, _, cx| on_toggle(cx))
        .child(div().text_color(palette.muted_foreground).child(icon(chevron, 14.0)))
        .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(
            div()
                .ml_auto()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(palette.muted_foreground)
                .child(summary),
        );
    sticky_section(header, is_open.then_some(body))
}

impl SessionView {
    fn step_line(
        &self,
        agent: &AgentView,
        step: &AgentStepView,
        label: String,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let state = step_state(step.state);
        if state == ItemState::Current {
            let now = self.store.read(cx).now;
            return current_step_card(agent, step, label, now, palette).into_any_element();
        }
        let line = div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h(px(22.0))
            .items_baseline()
            .justify_between()
            .gap_3()
            .text_size(px(13.0))
            .text_color(palette.muted_foreground);
        if state == ItemState::Upcoming {
            return line.child(label).into_any_element();
        }
        if step.state == StepState::Skipped {
            return line
                .child(div().line_through().child(label))
                .child(div().text_size(px(12.0)).child(tr!("retirée", "removed")))
                .into_any_element();
        }
        let (step_id, hover) = (step.id.clone(), palette.secondary.opacity(0.6));
        div()
            .id(SharedString::from(format!("step-line:{}", step.id)))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .mx(px(-8.0))
            .my(px(-4.0))
            .gap(px(2.0))
            .rounded(px(6.0))
            .px_2()
            .py_1()
            .cursor_pointer()
            .keyboard_stop(palette)
            .aria_label(tr!("Voir le récapitulatif de {label}", "See the recap of {label}"))
            .when(self.shown_step_id(agent) == Some(&step.id), |button| {
                button.bg(palette.secondary)
            })
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, window, cx| this.select_step(&step_id, window, cx)))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap_3()
                    .text_size(px(13.0))
                    .child(div().min_w_0().truncate().text_color(palette.subtle).child(label))
                    .children(active_ms(step).map(|took| {
                        div()
                            .flex_none()
                            .text_size(px(12.0))
                            .text_color(palette.muted_foreground)
                            .child(format::duration(took))
                    })),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground)
                    .child(step_details(step)),
            )
            .into_any_element()
    }

    fn loop_entry(
        &self,
        agent: &AgentView,
        found: &WorkflowLoop<'_>,
        state: ItemState,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let (_, _, accent) = tone(agent.status, palette);
        let max_passes = found.brick.max_passes;
        let pass = found.iterations[found.active_index()].pass.pass;
        let passes = match (state, max_passes) {
            (ItemState::Upcoming, max_passes) => max_passes.map(|count| format!("{count} passes max")),
            (_, Some(max_passes)) => Some(tr!("passe {pass} sur {max_passes}", "pass {pass} of {max_passes}")),
            (_, None) => Some(tr!("passe {pass}", "pass {pass}")),
        };
        let is_current = state == ItemState::Current;
        let mark = if is_current {
            div()
                .flex()
                .flex_none()
                .size(px(NODE_SIDE))
                .items_center()
                .justify_center()
                .rounded_full()
                .border(px(1.5))
                .border_color(accent)
                .bg(palette.background)
                .text_color(accent)
                .child(icon(icons::LOOP, 10.0))
        } else {
            node(state, agent.status, false, palette)
        };
        let steps = loop_steps(found);
        let lines = steps
            .into_iter()
            .filter(|step| step.state != StepState::Upcoming)
            .map(|step| {
                // Inside a loop every pass is numbered, the first one too, so the iterations read apart.
                let pass = step.pass;
                let label = format!("{}, {}", step.name, tr!("passe {pass}", "pass {pass}"));
                div().flex().child(self.step_line(agent, step, label, palette, cx))
            })
            .collect::<Vec<_>>();
        div().flex().items_start().gap_3().child(mark).child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .min_h(px(NODE_SIDE))
                        .items_baseline()
                        .justify_between()
                        .gap_3()
                        .text_size(px(13.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .map(|name| match state {
                                    ItemState::Current => name.font_weight(FontWeight::SEMIBOLD),
                                    ItemState::Upcoming => name.text_color(palette.muted_foreground),
                                    ItemState::Done => name.text_color(palette.subtle),
                                })
                                .child(found.brick.name.clone()),
                        )
                        .children(passes.map(|passes| {
                            div()
                                .flex_none()
                                .text_size(px(12.0))
                                .text_color(if is_current { accent } else { palette.muted_foreground })
                                .child(passes)
                        })),
                )
                .when(state != ItemState::Upcoming, |column| {
                    column.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .border_l(px(1.5))
                            .border_color(palette.line)
                            .pl_3()
                            .children(lines),
                    )
                }),
        )
    }

    /// The workflow from top to bottom; the steps done before the current one fold into a single line.
    fn timeline(&self, agent: &AgentView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let items = group_loops(&agent.steps, &store.factory.bricks);
        let states: Vec<_> = items.iter().map(item_state).collect();
        let done_count = folded_count(&states);
        let is_folded = done_count > 0 && !Preferences::of(cx).is_done_steps_open;
        let last = items.len().saturating_sub(1);
        let entries = items
            .iter()
            .zip(&states)
            .enumerate()
            .skip(if is_folded { done_count } else { 0 })
            .map(|(index, (item, state))| {
                entry(index == last, palette).child(match item {
                    RowItem::Step(step) => div()
                        .flex()
                        .items_start()
                        .gap_3()
                        .child(node(*state, agent.status, step.state == StepState::Skipped, palette))
                        .child(self.step_line(agent, step, step.name.clone(), palette, cx)),
                    RowItem::Loop(found) => self.loop_entry(agent, found, *state, palette, cx),
                })
            });
        let (hover, strong) = (palette.secondary.opacity(0.6), palette.foreground);
        div()
            .px_5()
            .pt_2()
            .pb_2()
            .when(done_count > 0, |timeline| {
                let done_ms: i64 = items[..done_count]
                    .iter()
                    .flat_map(item_steps)
                    .filter_map(active_ms)
                    .sum();
                let line = div()
                    .id("done-steps")
                    .tooltip(tip(if is_folded {
                        tr!("Afficher les étapes terminées", "Show the steps done")
                    } else {
                        tr!("Replier les étapes terminées", "Fold the steps done")
                    }))
                    .flex()
                    .mx(px(-8.0))
                    .my(px(-4.0))
                    .items_center()
                    .gap_3()
                    .rounded(px(6.0))
                    .px_2()
                    .py_1()
                    .text_size(px(13.0))
                    .text_color(palette.muted_foreground)
                    .cursor_pointer()
                    .keyboard_stop(palette)
                    .hover(move |style| style.bg(hover).text_color(strong))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        Preferences::change(cx, |preferences| preferences.is_done_steps_open = is_folded);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .size(px(NODE_SIDE))
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border(px(1.5))
                            .border_dashed()
                            .border_color(palette.slot)
                            .child(icon(
                                if is_folded {
                                    icons::CHEVRON_DOWN
                                } else {
                                    icons::CHEVRON_UP
                                },
                                10.0,
                            )),
                    );
                timeline.child(entry(false, palette).child(if is_folded {
                    line.child(
                        div()
                            .flex()
                            .flex_1()
                            .items_baseline()
                            .justify_between()
                            .gap_3()
                            // Folded from three steps on: always plural.
                            .child(tr!("{done_count} étapes terminées", "{done_count} steps done"))
                            .child(div().text_size(px(12.0)).child(format::duration(done_ms))),
                    )
                } else {
                    line.child(tr!("Replier les étapes terminées", "Fold the steps done"))
                }))
            })
            .children(entries)
    }

    fn merge_requests_body(&self, agent: &AgentView, palette: &Palette, cx: &Context<Self>) -> Div {
        if agent.merge_requests.is_empty() {
            return div()
                .px_5()
                .pb_4()
                .text_size(px(13.0))
                .text_color(palette.muted_foreground)
                .child(tr!("Aucune pour le moment.", "None yet."));
        }
        let bricks = &self.store.read(cx).factory.bricks;
        let lines = merge_requests::by_attention(&agent.merge_requests)
            .into_iter()
            .enumerate()
            .map(|(index, request)| merge_request_line(request, index, palette));
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px_3()
            .pb_3()
            .children(lines)
            .children(merge_requests::feedback_loop(agent, bricks).map(|found| {
                div()
                    .px(px(10.0))
                    .pt(px(6.0))
                    .child(feedback_loop_line(&found, palette))
            }))
    }

    fn copy_branch(&mut self, branch: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(branch.to_owned()));
        self.is_branch_copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_NOTICE).await;
            let _ = this.update(cx, |this, cx| {
                this.is_branch_copied = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn code_body(&self, agent: &AgentView, projects: &[&String], palette: &Palette, cx: &Context<Self>) -> Div {
        // The branch is empty until the agent has called work_on_branch.
        let branch = if agent.branch.is_empty() {
            div().text_size(px(13.0)).child(recap_row(
                tr!("Branche", "Branch"),
                tr!("pas encore créée", "not created yet"),
                palette,
            ))
        } else {
            let branch = agent.branch.clone();
            let (mark, label) = if self.is_branch_copied {
                (icons::CHECK, tr!("Branche copiée", "Branch copied"))
            } else {
                (icons::COPY, tr!("Copier la branche", "Copy the branch"))
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(palette.line)
                .py(px(2.0))
                .pl(px(10.0))
                .pr(px(2.0))
                .child(
                    div()
                        .id("branch")
                        .min_w_0()
                        .truncate()
                        .font_family(MONO_FONT)
                        .text_size(px(12.0))
                        .text_color(palette.subtle)
                        .tooltip(tip(branch.clone()))
                        .child(branch.clone()),
                )
                .child(icon_button(
                    "copy-branch",
                    mark,
                    14.0,
                    36.0,
                    label,
                    palette,
                    cx.listener(move |this, _, _, cx| this.copy_branch(&branch, cx)),
                ))
        };
        div().flex().flex_col().gap_3().px_5().pb_4().child(branch).child(
            div().flex().flex_col().gap_1().text_size(px(13.0)).children(
                projects
                    .iter()
                    .map(|project| div().truncate().child((*project).clone())),
            ),
        )
    }

    pub(crate) fn sidebar(&self, agent: &Arc<AgentView>, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let (now, back) = (store.now, self.store.clone());
        let preferences = Preferences::of(cx);
        let strong = palette.foreground;
        let head = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_2()
            .px_5()
            .py_4()
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.5))
                    .text_color(palette.muted_foreground)
                    .child(
                        div()
                            .id("back")
                            .flex()
                            .flex_none()
                            .ml(px(-4.0))
                            .min_h(px(32.0))
                            .items_center()
                            .gap(px(2.0))
                            .px_1()
                            .cursor_pointer()
                            .keyboard_stop(palette)
                            .hover(move |style| style.text_color(strong))
                            .on_click(move |_, _, cx| back.update(cx, |store, cx| store.back_to_board(cx)))
                            .child(icon(icons::CHEVRON_LEFT, 14.0))
                            .child(tr!("Usine", "Factory")),
                    )
                    .child("/")
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(MONO_FONT)
                            .text_color(palette.subtle)
                            .child(agent.ticket_ref.clone()),
                    ),
            )
            .when(agent.title != agent.ticket_ref, |head| {
                head.child(
                    div()
                        .text_size(px(19.0))
                        .line_height(px(25.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(agent.title.clone()),
                )
            })
            .child(status_pill(agent, now, palette));

        let summary = &agent.summary;
        let failed_count = agent
            .merge_requests
            .iter()
            .filter(|request| request.pipeline == Some(PipelineState::Failed))
            .count();
        let request_count = format::grouped(agent.merge_requests.len() as u64);
        let requests_summary = div().flex().items_center().gap(px(6.0)).map(|line| {
            if failed_count == 0 {
                return line.child(request_count);
            }
            let failed = if failed_count > 1 {
                tr!("{failed_count} en échec", "{failed_count} failed")
            } else {
                tr!("1 en échec", "1 failed")
            };
            line.child(format!("{request_count},"))
                .child(dot(7.0, palette.blocked))
                .child(div().text_color(palette.blocked_text).child(failed))
        });

        let projects: Vec<_> = std::iter::once(&agent.repo_name).chain(&agent.extra_repos).collect();
        let project_count = projects.len();
        let code_summary = if project_count > 1 {
            tr!("{project_count} dépôts", "{project_count} repositories")
        } else {
            tr!("1 dépôt", "1 repository")
        };

        let not_measured = || tr!("non mesuré", "not measured");
        let duration =
            |value: Option<u64>| value.map_or_else(not_measured, |value| format::duration(value.cast_signed()));
        let tokens = summary
            .tokens
            .as_ref()
            .map(|tokens| format::tokens(weighted_tokens(tokens)));
        let usage_summary = match &tokens {
            Some(count) => format!("{count} tokens"),
            None => duration(summary.active_ms),
        };
        let row = |term, value| recap_row(term, value, palette);
        let usage = div()
            .flex()
            .flex_col()
            .gap_1()
            .px_5()
            .pb_4()
            .text_size(px(13.0))
            .child(row(tr!("Durée active", "Active time"), duration(summary.active_ms)))
            .child(row(tr!("Temps d'attente", "Waiting time"), duration(summary.wait_ms)))
            .child(row("Tokens".to_owned(), tokens.unwrap_or_else(not_measured)))
            .child(row(
                tr!("Appels d'outils", "Tool calls"),
                summary.tool_calls.map_or_else(not_measured, format::grouped),
            ))
            .child(
                div()
                    .pt_1()
                    .text_size(px(12.0))
                    .text_color(palette.muted_foreground)
                    .child(tr!(
                        "Durées, tokens et appels d'outils ne comptent que les étapes closes : l'étape en cours n'est pas comptée.",
                        "Durations, tokens and tool calls count closed steps only: the current step is not counted."
                    )),
            );

        let view = cx.entity_id();
        let toggle = move |change: fn(&mut Preferences)| {
            move |cx: &mut App| {
                Preferences::change(cx, change);
                cx.notify(view);
            }
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .w(px(300.0))
            .h_full()
            .border_r_1()
            .border_color(palette.line)
            .child(head)
            .child(
                div()
                    .id("session-sections")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(section(
                        tr!("Étapes", "Steps"),
                        tr!("{} sur {}", "{} of {}", summary.done_step_count, summary.step_count),
                        preferences.is_steps_open,
                        palette,
                        toggle(|preferences| preferences.is_steps_open ^= true),
                        self.timeline(agent, palette, cx),
                    ))
                    .child(section(
                        "Merge requests".to_owned(),
                        requests_summary,
                        preferences.is_merge_requests_open,
                        palette,
                        toggle(|preferences| preferences.is_merge_requests_open ^= true),
                        self.merge_requests_body(agent, palette, cx),
                    ))
                    .child(section(
                        "Code".to_owned(),
                        code_summary,
                        preferences.is_code_open,
                        palette,
                        toggle(|preferences| preferences.is_code_open ^= true),
                        self.code_body(agent, &projects, palette, cx),
                    ))
                    .child(section(
                        tr!("Consommation", "Usage"),
                        usage_summary,
                        preferences.is_usage_open,
                        palette,
                        toggle(|preferences| preferences.is_usage_open ^= true),
                        usage,
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::ItemState::{Current, Done, Upcoming};
    use super::*;

    #[test]
    fn steps_done_fold_only_from_three_on_and_when_all_are_done() {
        assert_eq!(folded_count(&[Done, Done, Current]), 0);
        assert_eq!(folded_count(&[Done, Done, Done, Current, Upcoming]), 3);
        assert_eq!(folded_count(&[Done, Upcoming, Done, Current]), 0);
        assert_eq!(folded_count(&[Done, Done, Done]), 0);
    }
}
