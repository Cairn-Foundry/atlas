// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The panel beside a session: its workflow, merge requests, code and usage, in cards that fold.

use std::sync::Arc;
use std::time::Duration;

use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::format;
use crate::groups::{self, Sections};
use crate::icons::{self, icon};
use crate::merge_requests;
use crate::model::{AgentStatus, AgentStepView, AgentView, PipelineState, StepState};
use crate::preferences::Preferences;
use crate::recap::{feedback_loop_line, merge_request_line};
use crate::session_view::SessionView;
use crate::theme::{MONO_FONT, Palette, text};
use crate::thread_card::step_mark;
use crate::ui::{dot, icon_button, panel_card, panel_line, pressable, recap_row, scrolling, side_panel, tip};
use crate::workflow::{RowItem, WorkflowLoop, active_ms, elapsed_label, group_loops, weighted_tokens};

const COPIED_NOTICE: Duration = Duration::from_millis(1500);
/// Below this many steps done, folding them would hide more than it saves.
const FOLD_THRESHOLD: usize = 3;
const MARK_SIDE: f32 = 16.0;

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

const STEPS: &str = "steps";
const MERGE_REQUESTS: &str = "merge-requests";
const CODE: &str = "code";
const USAGE: &str = "usage";

fn section_keys() -> Vec<String> {
    [STEPS, MERGE_REQUESTS, CODE, USAGE].map(str::to_owned).to_vec()
}

/// A titled card of the panel that folds to its header, which still says what it holds.
fn section(
    key: &str,
    title: String,
    summary: impl IntoElement,
    is_open: bool,
    on_toggle: impl Fn(&mut App) + 'static,
    body: impl IntoElement,
    cx: &Context<SessionView>,
) -> Div {
    let palette = &Palette::of(cx);
    let chevron = if is_open {
        icons::CHEVRON_DOWN
    } else {
        icons::CHEVRON_RIGHT
    };
    let header = div()
        .flex()
        .items_center()
        .gap_2()
        .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
        .child(
            div()
                .ml_auto()
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(6.0))
                .text_size(text::SMALL)
                .text_color(palette.muted_foreground)
                .child(summary),
        )
        .child(
            div()
                .flex_none()
                .text_color(palette.muted_foreground)
                .child(icon(chevron, 14.0)),
        );
    let header = pressable(header, format!("section:{key}"), palette)
        .aria_expanded(is_open)
        .on_click(move |_, _, cx| on_toggle(cx));
    let header = groups::movable(header, Sections::Session, key, &title, section_keys(), palette, cx);
    panel_card(palette).child(header).children(is_open.then_some(body))
}

impl SessionView {
    /// A step of the workflow; one that is closed opens its recap.
    fn step_line(
        &self,
        agent: &AgentView,
        step: &AgentStepView,
        label: String,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mark = step_mark(step.state, MARK_SIDE, palette);
        let name = div().child(label.clone());
        match step.state {
            StepState::Current => {
                let model = match step.effort {
                    Some(effort) => format!("{}, {}", step.model, effort.as_str()),
                    None => step.model.clone(),
                };
                let took = elapsed_label(agent, self.store.read(cx).now);
                div()
                    .flex()
                    .flex_col()
                    .child(panel_line(mark, name.font_weight(FontWeight::SEMIBOLD), took, palette))
                    .child(
                        div()
                            .pl(px(MARK_SIDE + 12.0))
                            .text_size(text::SMALL)
                            .line_height(px(16.0))
                            .text_color(palette.muted_foreground)
                            .child(model),
                    )
                    .into_any_element()
            }
            StepState::Upcoming => {
                panel_line(mark, name.text_color(palette.muted_foreground), None, palette).into_any_element()
            }
            StepState::Skipped => {
                let name = name.text_color(palette.muted_foreground).line_through();
                panel_line(mark, name, Some(tr!("retirée", "removed")), palette).into_any_element()
            }
            StepState::Done | StepState::External => {
                let (step_id, is_shown) = (step.id.clone(), self.shown_step_id(agent) == Some(&step.id));
                let took = active_ms(step).map(format::duration);
                pressable(
                    panel_line(mark, name, took, palette),
                    format!("step-line:{}", step.id),
                    palette,
                )
                .aria_label(tr!("Voir le récapitulatif de {label}", "See the recap of {label}"))
                .when(is_shown, |line| line.bg(palette.selected))
                .on_click(cx.listener(move |this, _, window, cx| this.select_step(&step_id, window, cx)))
                .into_any_element()
            }
        }
    }

    fn loop_entry(
        &self,
        agent: &AgentView,
        found: &WorkflowLoop<'_>,
        state: ItemState,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let max_passes = found.brick.max_passes;
        let pass = found.iterations[found.active_index()].pass.pass;
        let passes = match (state, max_passes) {
            (ItemState::Upcoming, max_passes) => max_passes.map(|count| format!("{count} passes max")),
            (_, Some(max_passes)) => Some(tr!("passe {pass} sur {max_passes}", "pass {pass} of {max_passes}")),
            (_, None) => Some(tr!("passe {pass}", "pass {pass}")),
        };
        let mark = match state {
            ItemState::Current => StepState::Current,
            ItemState::Upcoming => StepState::Upcoming,
            ItemState::Done => StepState::Done,
        };
        let name = div().child(found.brick.name.clone()).map(|name| match state {
            ItemState::Current => name.font_weight(FontWeight::SEMIBOLD),
            ItemState::Upcoming => name.text_color(palette.muted_foreground),
            ItemState::Done => name,
        });
        let lines = loop_steps(found)
            .into_iter()
            .filter(|step| step.state != StepState::Upcoming)
            .map(|step| {
                // Inside a loop every pass is numbered, the first one too, so the iterations read apart.
                let pass = step.pass;
                let label = format!("{}, {}", step.name, tr!("passe {pass}", "pass {pass}"));
                self.step_line(agent, step, label, palette, cx)
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(panel_line(step_mark(mark, MARK_SIDE, palette), name, passes, palette))
            .when(state != ItemState::Upcoming, |column| {
                column.child(div().flex().flex_col().gap_3().pl(px(MARK_SIDE + 12.0)).children(lines))
            })
    }

    /// The workflow from top to bottom; the steps done before the current one fold into a single line.
    fn timeline(&self, agent: &AgentView, palette: &Palette, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let items = group_loops(&agent.steps, &store.factory.bricks);
        let states: Vec<_> = items.iter().map(item_state).collect();
        let done_count = folded_count(&states);
        let is_folded = done_count > 0 && !Preferences::of(cx).is_done_steps_open;
        let entries = items
            .iter()
            .zip(&states)
            .skip(if is_folded { done_count } else { 0 })
            .map(|(item, state)| match item {
                RowItem::Step(step) => self.step_line(agent, step, step.name.clone(), palette, cx),
                RowItem::Loop(found) => self.loop_entry(agent, found, *state, palette, cx).into_any_element(),
            });
        let fold = (done_count > 0).then(|| {
            let done_ms: i64 = items[..done_count]
                .iter()
                .flat_map(item_steps)
                .filter_map(active_ms)
                .sum();
            let (chevron, label, took) = if is_folded {
                // Folded from three steps on: always plural.
                let label = tr!("{done_count} étapes terminées", "{done_count} steps done");
                (icons::CHEVRON_RIGHT, label, Some(format::duration(done_ms)))
            } else {
                let label = tr!("Replier les étapes terminées", "Fold the steps done");
                (icons::CHEVRON_DOWN, label, None)
            };
            let mark = div()
                .flex()
                .flex_none()
                .size(px(MARK_SIDE))
                .items_center()
                .justify_center()
                .child(icon(chevron, 14.0));
            pressable(
                panel_line(mark, div().child(label), took, palette),
                "done-steps".to_owned(),
                palette,
            )
            .text_color(palette.muted_foreground)
            .aria_expanded(!is_folded)
            .on_click(cx.listener(move |_, _, _, cx| {
                Preferences::change(cx, |preferences| preferences.is_done_steps_open = is_folded);
                cx.notify();
            }))
        });
        div().flex().flex_col().gap_3().children(fold).children(entries)
    }

    fn merge_requests_body(&self, agent: &AgentView, palette: &Palette, cx: &Context<Self>) -> Div {
        let bricks = &self.store.read(cx).factory.bricks;
        let lines = merge_requests::by_attention(&agent.merge_requests)
            .into_iter()
            .map(|request| merge_request_line(request, &self.store, palette));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(lines)
            .children(merge_requests::feedback_loop(agent, bricks).map(|found| feedback_loop_line(&found, palette)))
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
            div()
                .text_color(palette.muted_foreground)
                .child(tr!("Branche pas encore créée", "Branch not created yet"))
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
                .my(px(-6.0))
                .child(
                    div()
                        .id("branch")
                        .min_w_0()
                        .truncate()
                        .font_family(MONO_FONT)
                        .text_size(text::SMALL)
                        .text_color(palette.subtle)
                        .tooltip(tip(branch.clone()))
                        .child(branch.clone()),
                )
                .child(icon_button(
                    "copy-branch",
                    mark,
                    label,
                    palette,
                    cx.listener(move |this, _, _, cx| this.copy_branch(&branch, cx)),
                ))
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .children(
                projects
                    .iter()
                    .map(|project| div().truncate().child((*project).clone())),
            )
            .child(branch)
    }

    fn usage_body(agent: &AgentView, tokens: Option<String>, palette: &Palette) -> Div {
        let summary = &agent.summary;
        let not_measured = || tr!("non mesuré", "not measured");
        let duration =
            |value: Option<u64>| value.map_or_else(not_measured, |value| format::duration(value.cast_signed()));
        let row = |term, value| recap_row(term, value, palette);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .text_size(text::LABEL)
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
                    .text_size(text::SMALL)
                    .line_height(px(16.0))
                    .text_color(palette.muted_foreground)
                    .child(tr!(
                        "L'étape en cours n'est pas comptée.",
                        "The current step is not counted."
                    )),
            )
    }

    pub(crate) fn sidebar(&self, agent: &Arc<AgentView>, palette: &Palette, cx: &Context<Self>) -> Div {
        let preferences = Preferences::of(cx);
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
        let tokens = summary
            .tokens
            .as_ref()
            .map(|tokens| format::tokens(weighted_tokens(tokens)));
        let usage_summary = match (&tokens, summary.active_ms) {
            (Some(count), _) => format!("{count} tokens"),
            (None, Some(active)) => format::duration(active.cast_signed()),
            (None, None) => String::new(),
        };

        let view = cx.entity_id();
        let toggle = move |change: fn(&mut Preferences)| {
            move |cx: &mut App| {
                Preferences::change(cx, change);
                cx.notify(view);
            }
        };
        // What holds the agent, in the words of the daemon: the header only says that it is held.
        let reason = agent
            .status_reason
            .clone()
            .filter(|_| matches!(agent.status, AgentStatus::Waiting | AgentStatus::Blocked));
        let steps = section(
            STEPS,
            tr!("Étapes", "Steps"),
            tr!("{} sur {}", "{} of {}", summary.done_step_count, summary.step_count),
            preferences.is_steps_open,
            toggle(|preferences| preferences.is_steps_open ^= true),
            self.timeline(agent, palette, cx),
            cx,
        );
        let merge_requests = (!agent.merge_requests.is_empty()).then(|| {
            section(
                MERGE_REQUESTS,
                "Merge requests".to_owned(),
                requests_summary,
                preferences.is_merge_requests_open,
                toggle(|preferences| preferences.is_merge_requests_open ^= true),
                self.merge_requests_body(agent, palette, cx),
                cx,
            )
        });
        let code = section(
            CODE,
            "Code".to_owned(),
            code_summary,
            preferences.is_code_open,
            toggle(|preferences| preferences.is_code_open ^= true),
            self.code_body(agent, &projects, palette, cx),
            cx,
        );
        let usage = section(
            USAGE,
            tr!("Consommation", "Usage"),
            usage_summary,
            preferences.is_usage_open,
            toggle(|preferences| preferences.is_usage_open ^= true),
            Self::usage_body(agent, tokens, palette),
            cx,
        );
        let mut cards = vec![(STEPS, steps), (CODE, code), (USAGE, usage)];
        cards.extend(merge_requests.map(|card| (MERGE_REQUESTS, card)));
        let order = groups::order(Sections::Session, &section_keys(), preferences);
        cards.sort_by_key(|(key, _)| order.iter().position(|placed| placed == key));
        let sections = div()
            .flex()
            .flex_col()
            .gap_3()
            .children(reason.map(|reason| {
                panel_card(palette)
                    .text_color(palette.tone_text(agent.status))
                    .child(reason)
            }))
            .children(cards.into_iter().map(|(_, card)| card));
        div()
            .flex_none()
            .h_full()
            .p_3()
            .child(side_panel(palette).child(scrolling("session-sections", div().flex_1().min_h_0()).child(sections)))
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
