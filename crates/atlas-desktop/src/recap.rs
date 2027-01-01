// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What a step delivered and took, and the merge requests of an agent in a few lines.

use std::sync::Arc;

use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::format;
use crate::markdown::{is_external_link, markdown};
use crate::merge_requests::{self, FeedbackLoop, LoopPhase};
use crate::model::{AgentStepView, AgentView, MergeRequestState, MergeRequestView, PipelineState, StepUsage};
use crate::store::Store;
use crate::theme::{Palette, text};
use crate::ui::{dot, pressable, pulsing_dot, recap_row, ruled, tip};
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

/// The title of a field the shipped bricks deliver; a field of a brick the user wrote keeps its own name.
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
                        tr!("Attente de votre réponse", "Waiting for you"),
                        format::duration(step.wait_ms),
                    ))
                })
                .child(row(tr!("Modèle", "Model"), step.model.clone()))
                .children(
                    step.effort
                        .map(|effort| row(tr!("Effort", "Effort"), effort.as_str().to_owned())),
                )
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

/// What the loop of an agent on the feedback of its merge requests is doing; in red only when the user is needed.
pub fn feedback_loop_line(found: &FeedbackLoop, palette: &Palette) -> Div {
    let pass = match found.max_passes {
        Some(max_passes) => tr!("passe {}/{max_passes}", "pass {}/{max_passes}", found.pass),
        None => tr!("passe {}", "pass {}", found.pass),
    };
    let needs_user = found.phase == LoopPhase::Held;
    let label = found.reason.clone().unwrap_or_else(|| found.phase.label());
    div()
        .text_size(text::SMALL)
        .text_color(if needs_user {
            palette.blocked_text
        } else {
            palette.muted_foreground
        })
        .child(format!("{label} {} {pass}", crate::format::MIDDLE_DOT))
}

/// One merge request in two lines, which open it: where it is with its pipeline, then its threads.
pub fn merge_request_line(request: &MergeRequestView, store: &Entity<Store>, palette: &Palette) -> Stateful<Div> {
    let url = request.url.clone();
    let state = request.state.filter(|state| *state != MergeRequestState::Open);
    let standing = div()
        .flex()
        .flex_col()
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
                        .font_weight(FontWeight::MEDIUM)
                        .child(merge_requests::reference(request)),
                )
                .children(request.pipeline.map(|pipeline| {
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(text::SMALL)
                        .text_color(if pipeline == PipelineState::Failed {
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
                .text_size(text::SMALL)
                .line_height(px(16.0))
                .text_color(if request.pending_threads > 0 {
                    palette.waiting_text
                } else {
                    palette.muted_foreground
                })
                .child(merge_requests::progress(request)),
        )
        .children(request.read_error.clone().map(|error| {
            div()
                .text_size(text::SMALL)
                .text_color(palette.blocked_text)
                .child(tr!("Lecture impossible : {error}", "Cannot be read: {error}"))
        }));
    let id = format!("merge-request:{}", request.url);
    let line = if is_external_link(&request.url) {
        let store = store.clone();
        pressable(standing, id, palette)
            .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_link(&url, cx)))
    } else {
        standing.id(SharedString::from(id))
    };
    line.when_some(request.title.clone(), |line, title| line.tooltip(tip(title)))
}
