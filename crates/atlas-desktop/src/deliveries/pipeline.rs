// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pipeline of a delivery, job by job, as it runs.

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use chrono::{DateTime, Utc};
use gpui_kit::{
    Div, FontWeight, Hsla, InteractiveElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};

use super::heading;
use crate::format::{elapsed, parse_date};
use crate::markdown::is_external_link;
use crate::model::{JobState, JobView, PipelineState};
use crate::theme::{Palette, text};
use crate::ui::{KeyboardStop as _, tip};

const STAGE_WIDTH: f32 = 110.0;

/// The icon of a job, its ink and its fill.
fn look(job: &JobView, palette: &Palette) -> (IconName, Hsla, Hsla) {
    match job.state {
        JobState::Success => (IconName::Check, palette.success_text, palette.success.opacity(0.12)),
        // It holds nothing back, and does not look as if it did.
        JobState::Failed if job.is_optional => (IconName::Warning, palette.waiting_text, palette.waiting_wash),
        JobState::Failed => (IconName::Close, palette.blocked_text, palette.blocked.opacity(0.14)),
        JobState::Running => (IconName::Refresh, palette.accent_text, palette.accent_wash),
        JobState::Pending => (IconName::Clock, palette.subtle, palette.bubble),
        JobState::Canceled | JobState::Skipped => (IconName::Minus, palette.subtle, palette.bubble),
    }
}

fn state_label(job: &JobView) -> String {
    match job.state {
        JobState::Success => tr!("réussi", "succeeded"),
        JobState::Failed if job.is_optional => tr!("en échec, sans bloquer", "failed, without blocking"),
        JobState::Failed => tr!("en échec", "failed"),
        JobState::Running => tr!("en cours", "running"),
        JobState::Pending => tr!("en attente", "waiting"),
        JobState::Canceled => tr!("annulé", "canceled"),
        JobState::Skipped => tr!("pas lancé", "not run"),
    }
}

/// How long a job ran, or has been running.
fn time_of(job: &JobView, now: DateTime<Utc>) -> Option<String> {
    let started = job.started_at.as_deref()?;
    match job.state {
        JobState::Running => Some(elapsed(started, now)),
        JobState::Success | JobState::Failed => Some(elapsed(started, parse_date(job.ended_at.as_deref()?)?)),
        _ => None,
    }
}

/// The state of the whole in a few words, and its colour.
fn summary(jobs: &[JobView], palette: &Palette) -> (String, Hsla) {
    let count = |is_counted: &dyn Fn(&JobView) -> bool| jobs.iter().filter(|job| is_counted(job)).count();
    let failed = count(&|job| job.state == JobState::Failed && !job.is_optional);
    let going = count(&|job| job.state.is_going());
    let done = jobs.len() - going;
    if failed > 0 {
        let label = match failed {
            1 => tr!("1 job en échec", "1 job failed"),
            _ => tr!("{failed} jobs en échec", "{failed} jobs failed"),
        };
        return (label, palette.blocked_text);
    }
    if going > 0 {
        let total = jobs.len();
        return (
            tr!("En cours, {done} sur {total}", "Running, {done} of {total}"),
            palette.accent_text,
        );
    }
    if count(&|job| job.state == JobState::Canceled) > 0 {
        return (tr!("Annulée", "Canceled"), palette.subtle);
    }
    (tr!("Tout est passé", "Everything passed"), palette.success_text)
}

/// The jobs by stage, the stages in the order they first come in.
fn stages(jobs: &[JobView]) -> Vec<(Option<&str>, Vec<&JobView>)> {
    let mut stages: Vec<(Option<&str>, Vec<&JobView>)> = Vec::new();
    for job in jobs {
        let stage = job.stage.as_deref();
        match stages.iter_mut().find(|(name, _)| *name == stage) {
            Some((_, jobs)) => jobs.push(job),
            None => stages.push((stage, vec![job])),
        }
    }
    stages
}

/// Always there, whatever is known of the jobs: `None` while they are read for the first time.
pub(super) fn pipeline_card(
    jobs: Option<&Result<Vec<JobView>, String>>,
    pipeline: PipelineState,
    now: DateTime<Utc>,
    palette: &Palette,
) -> Div {
    let column = div().flex().flex_col().gap_3();
    let title = heading(tr!("Pipeline", "Pipeline"));
    let nothing = match jobs {
        None => Some(tr!("Lecture des jobs...", "Reading the jobs...")),
        Some(Err(reason)) => Some(reason.clone()),
        Some(Ok(jobs)) if jobs.is_empty() => Some(match pipeline {
            PipelineState::Running => tr!(
                "La pipeline du dernier commit démarre.",
                "The pipeline of the last commit is starting."
            ),
            _ => tr!(
                "Aucune pipeline sur le dernier commit.",
                "No pipeline on the last commit."
            ),
        }),
        Some(Ok(_)) => None,
    };
    if let Some(nothing) = nothing {
        let note = div().text_size(text::BODY).text_color(palette.subtle).child(nothing);
        return column.child(title).child(note);
    }
    let jobs = jobs.and_then(|jobs| jobs.as_ref().ok()).map_or(&[][..], Vec::as_slice);
    let (label, color) = summary(jobs, palette);
    let has_stages = jobs.iter().any(|job| job.stage.is_some());
    let mut index = 0;
    let rows = stages(jobs).into_iter().map(|(stage, jobs)| {
        let chips = jobs.into_iter().map(|job| {
            index += 1;
            let (icon, ink, fill) = look(job, palette);
            let chip = div()
                .id(SharedString::from(format!("job:{index}")))
                .flex()
                .items_center()
                .gap_2()
                .h(px(28.0))
                .px_3()
                .rounded(px(14.0))
                .bg(fill)
                .text_size(text::LABEL)
                .tooltip(tip(format!("{}, {}", job.name, state_label(job))))
                .child(Icon::new(icon).color(ink))
                .child(div().font_weight(FontWeight::MEDIUM).child(job.name.clone()))
                .children(time_of(job, now).map(|time| div().text_color(palette.subtle).child(time)));
            match job.url.clone().filter(|url| is_external_link(url)) {
                Some(url) => chip
                    .cursor_pointer()
                    .keyboard_stop(palette)
                    .aria_label(format!("{}, {}", job.name, state_label(job)))
                    .hover(|style| style.opacity(0.75))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
                None => chip,
            }
        });
        div()
            .flex()
            .gap_3()
            .when(has_stages, |row| {
                row.child(
                    div()
                        .flex_none()
                        .w(px(STAGE_WIDTH))
                        .pt(px(5.0))
                        .truncate()
                        .text_size(text::LABEL)
                        .text_color(palette.subtle)
                        .children(stage.map(str::to_owned)),
                )
            })
            .child(div().flex().flex_wrap().flex_1().min_w_0().gap_2().children(chips))
    });
    let rows: Vec<_> = rows.collect();
    column
        .child(
            div().flex().items_center().gap_3().child(title).child(
                div()
                    .text_size(text::LABEL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(label),
            ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded(px(18.0))
                .border_1()
                .border_color(palette.line)
                .children(rows),
        )
}
