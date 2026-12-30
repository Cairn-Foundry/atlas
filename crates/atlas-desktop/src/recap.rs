// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a step delivered and took, what a whole workflow took, and its merge requests in a few lines.

use std::sync::Arc;

use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::format;
use crate::markdown::{is_external_link, markdown};
use crate::merge_requests::{self, FeedbackLoop, LoopPhase};
use crate::model::{AgentStepView, AgentView, MergeRequestState, MergeRequestView, PipelineState, StepUsage};
use crate::store::Store;
use crate::theme::{MONO_FONT, Palette, text};
use crate::ui::{KeyboardStop as _, dot, pulsing_dot, recap_row, ruled, tag, tip};
use crate::workflow::{active_ms, weighted_tokens};

pub fn tokens_title() -> String {
    tr!(
        "Coût en équivalent tokens d'entrée : les relectures du cache comptent pour un dixième",
        "Cost in input-token equivalents: cache re-reads count for a tenth"
    )
}

fn not_measured() -> String {
    tr!("non mesuré", "not measured")
}

/// "pass 2" for a repeated step, nothing for one that ran once.
pub fn pass_label(pass: u32) -> Option<String> {
    (pass > 1).then(|| tr!("passe {pass}", "pass {pass}"))
}

/// The title of a field the shipped bricks deliver; a field of a brick the master wrote keeps its own name.
pub fn field_title(name: &str) -> String {
    match name {
        "added" => tr!("Tests ajoutés", "Tests added"),
        "approach" => tr!("Approche", "Approach"),
        "checks" => tr!("Vérifications", "Checks"),
        "choices" => tr!("Choix", "Choices"),
        "command" => tr!("Commande", "Command"),
        "commits" => tr!("Commits", "Commits"),
        "criteria" => tr!("Critères d'acceptation", "Acceptance criteria"),
        "deviations" => tr!("Écarts au plan", "Deviations from the plan"),
        "done" => tr!("Réalisé", "Done"),
        "declined" => tr!("Laissés en l'état", "Left as they are"),
        "dropped" => tr!("Écartés", "Set aside"),
        "feedback" => tr!("Retours des MRs", "Feedback of the MRs"),
        "files" => tr!("Fichiers concernés", "Files concerned"),
        "findings" => tr!("Problèmes relevés", "Findings"),
        "fixed" => tr!("Corrigés", "Fixed"),
        "goal" => tr!("Objectif", "Goal"),
        "limits" => tr!("Limites", "Limits"),
        "method" => tr!("Méthode", "Method"),
        "need" => tr!("Besoin", "Need"),
        "plan" => tr!("Plan", "Plan"),
        "published" => tr!("Publié", "Published"),
        "questions" => tr!("Questions ouvertes", "Open questions"),
        "refused" => tr!("Non corrigés", "Not fixed"),
        "result" => tr!("Résultat", "Result"),
        "risks" => tr!("Risques", "Risks"),
        "size" => tr!("Taille", "Size"),
        "steps" => tr!("Étapes", "Steps"),
        "tests" => tr!("Tests", "Tests"),
        "ticket" => tr!("Ticket", "Ticket"),
        "uncovered" => tr!("Non couvert", "Uncovered"),
        other => {
            let mut letters = other.chars();
            letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect())
                .unwrap_or_default()
        }
    }
}

fn usage_rows(usage: &StepUsage, palette: &Palette) -> [Div; 4] {
    [
        (tr!("Tokens en entrée", "Input tokens"), usage.input_tokens),
        (tr!("Tokens en sortie", "Output tokens"), usage.output_tokens),
        (tr!("Cache relu", "Cache read"), usage.cache_read_tokens),
        (tr!("Cache écrit", "Cache written"), usage.cache_write_tokens),
    ]
    .map(|(term, count)| recap_row(term, format::grouped(count), palette))
}

/// The fields a step handed over as it closed.
pub fn delivered(agent: &Arc<AgentView>, step: &AgentStepView, store: &Entity<Store>, cx: &App) -> Vec<Div> {
    let palette = Palette::of(cx);
    step.delivered
        .iter()
        .map(|field| {
            let id = format!("delivered:{}:{}", step.id, field.name);
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(text::SMALL)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.muted_foreground)
                        .child(field_title(&field.name)),
                )
                .child(markdown(id, &field.text, std::slice::from_ref(agent), &[], store))
        })
        .collect()
}

/// What a finished step delivered, and what it took: time, model, tools and tokens, each kind apart.
pub fn step_recap(agent: &Arc<AgentView>, step: &AgentStepView, store: &Entity<Store>, cx: &App) -> Div {
    let palette = Palette::of(cx);
    let row = |term, value| recap_row(term, value, &palette);
    let fields = delivered(agent, step, store, cx);
    div()
        .flex()
        .flex_col()
        .gap_3()
        .text_size(text::SMALL)
        .line_height(px(16.0))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .child(
                    div()
                        .text_size(text::LABEL)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(step.name.clone()),
                )
                .children(pass_label(step.pass).map(|pass| div().text_color(palette.muted_foreground).child(pass))),
        )
        .when(!fields.is_empty(), |recap| {
            recap.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .pb_3()
                    .border_b_1()
                    .border_color(palette.border)
                    .children(fields),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(row(
                    tr!("Durée active", "Active time"),
                    active_ms(step).map_or_else(not_measured, format::duration),
                ))
                .when(step.wait_ms > 0, |rows| {
                    rows.child(row(
                        tr!("Attente du maître", "Waiting for the master"),
                        format::duration(step.wait_ms),
                    ))
                })
                .child(row(tr!("Modèle", "Model"), step.model.clone()))
                .children(step.effort.clone().map(|effort| row(tr!("Effort", "Effort"), effort)))
                .child(row(
                    tr!("Appels d'outils", "Tool calls"),
                    step.tool_calls
                        .map_or_else(not_measured, |count| format::grouped(count.into())),
                ))
                .children(
                    step.findings
                        .map(|count| row(tr!("Problèmes relevés", "Findings"), format::grouped(count.into()))),
                ),
        )
        .child(match &step.usage {
            None => ruled(&palette).child(row(tr!("Tokens", "Tokens"), not_measured())),
            Some(usage) => ruled(&palette).children(usage_rows(usage, &palette)).child(
                div().id("weighted-tokens").tooltip(tip(tokens_title())).child(row(
                    tr!("Coût en équivalent entrée", "Cost in input equivalents"),
                    format::grouped(weighted_tokens(usage)),
                )),
            ),
        })
}

/// A whole workflow at a glance: its time, tokens, progress and merge requests.
pub fn workflow_summary(agent: &AgentView, palette: &Palette) -> Div {
    let summary = &agent.summary;
    let row = |term, value| recap_row(term, value, palette);
    let duration = |value: Option<u64>| value.map_or_else(not_measured, |value| format::duration(value.cast_signed()));
    let total = summary
        .active_ms
        .zip(summary.wait_ms)
        .map(|(active, wait)| active + wait);
    let count = |value: u32| format::grouped(value.into());
    div()
        .flex()
        .flex_col()
        .gap_3()
        .text_size(text::SMALL)
        .line_height(px(16.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(row(tr!("Durée active", "Active time"), duration(summary.active_ms)))
                .child(row(tr!("Temps d'attente", "Waiting time"), duration(summary.wait_ms)))
                .child(row(tr!("Durée totale", "Total duration"), duration(total)))
                .child(row(
                    tr!("Étapes terminées", "Steps done"),
                    format!("{} / {}", count(summary.done_step_count), count(summary.step_count)),
                ))
                .child(row(
                    tr!("Passes de boucle", "Loop passes"),
                    count(summary.loop_pass_count),
                ))
                .child(row(
                    tr!("Appels d'outils", "Tool calls"),
                    summary.tool_calls.map_or_else(not_measured, format::grouped),
                )),
        )
        .child(match &summary.tokens {
            None => ruled(palette).child(row(tr!("Tokens", "Tokens"), not_measured())),
            Some(usage) => ruled(palette).children(usage_rows(usage, palette)),
        })
        .child(div().text_color(palette.muted_foreground).child(tr!(
            "Durées, tokens et appels d'outils ne comptent que les étapes closes : l'étape en cours n'est pas comptée.",
            "Durations, tokens and tool calls count closed steps only: the current step is not counted."
        )))
        .child(if agent.merge_requests.is_empty() {
            ruled(palette)
                .text_color(palette.muted_foreground)
                .child(tr!("Aucune MR", "No MR"))
        } else {
            ruled(palette).gap_3().children(
                agent
                    .merge_requests
                    .iter()
                    .map(|request| merge_request_summary(request, palette)),
            )
        })
}

/// The only colour of a merge request: its pipeline. Running stays neutral, blue already means an agent at work.
pub fn pipeline_dot(pipeline: PipelineState, side: f32, palette: &Palette) -> AnyElement {
    let color = match pipeline {
        PipelineState::Running => return pulsing_dot(side, palette.subtle),
        PipelineState::None => {
            return dot(side, gpui_kit::transparent_black())
                .border(px(1.5))
                .border_color(palette.muted_foreground)
                .into_any_element();
        }
        PipelineState::Success => palette.success,
        PipelineState::Failed => palette.blocked,
        PipelineState::Canceled => palette.muted_foreground,
    };
    dot(side, color).into_any_element()
}

/// What the loop of an agent on the feedback of its merge requests is doing; in red only when the master is needed.
pub fn feedback_loop_line(found: &FeedbackLoop, palette: &Palette) -> Div {
    let pass = match found.max_passes {
        Some(max_passes) => tr!("passe {}/{max_passes}", "pass {}/{max_passes}", found.pass),
        None => tr!("passe {}", "pass {}", found.pass),
    };
    let needs_master = matches!(found.phase, LoopPhase::Held | LoopPhase::Exhausted);
    let says_why = matches!(found.phase, LoopPhase::Held | LoopPhase::Watching);
    let label = found
        .reason
        .clone()
        .filter(|_| says_why)
        .unwrap_or_else(|| found.phase.label());
    div()
        .text_size(text::SMALL)
        .text_color(if needs_master {
            palette.blocked_text
        } else {
            palette.muted_foreground
        })
        .child(format!("{label} {} {pass}", crate::format::MIDDLE_DOT))
}

/// One merge request in three lines: where it is and its pipeline, its title, then its threads with the link.
pub fn merge_request_summary(request: &MergeRequestView, palette: &Palette) -> Div {
    let url = request.url.clone();
    let project = request
        .project
        .rsplit('/')
        .next()
        .unwrap_or(&request.project)
        .to_owned();
    let state = request.state.filter(|state| *state != MergeRequestState::Open);
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap_1()
        .text_size(text::SMALL)
        .line_height(px(16.0))
        .child(
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .gap(px(6.0))
                        .font_family(MONO_FONT)
                        .text_color(palette.muted_foreground)
                        .child(div().min_w_0().truncate().child(project))
                        .children(
                            merge_requests::number(request)
                                .map(|number| div().flex_none().text_color(palette.foreground).child(number)),
                        ),
                )
                .children(state.map(|state| tag(merge_requests::state_label(state), palette)))
                .children(request.pipeline.map(|pipeline| {
                    div()
                        .ml_auto()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.0))
                        .text_color(palette.muted_foreground)
                        .child(pipeline_dot(pipeline, 8.0, palette))
                        .child(merge_requests::pipeline_label(pipeline))
                })),
        )
        .children(request.title.clone().map(|title| {
            div()
                .text_size(text::LABEL)
                .line_height(px(18.0))
                .truncate()
                .child(title)
        }))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap_3()
                .text_color(palette.muted_foreground)
                .child(div().min_w_0().child(merge_requests::progress(request)))
                .when(is_external_link(&request.url), |line| {
                    line.child(
                        div()
                            .id(SharedString::from(format!("open:{}", request.url)))
                            .ml_auto()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.foreground)
                            .cursor_pointer()
                            .keyboard_stop(palette)
                            .hover(|style| style.underline())
                            .on_click(move |_, _, cx| cx.open_url(&url))
                            .child(tr!("Ouvrir la MR", "Open the MR")),
                    )
                }),
        )
        .children(request.read_error.clone().map(|error| {
            div()
                .text_color(palette.blocked_text)
                .child(tr!("Lecture impossible : {error}", "Cannot be read: {error}"))
        }))
}
