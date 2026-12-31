// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the factory consumed over a period the master picks, added up by the daemon.

use adret::metrics::radius;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    Context, Div, Entity, FontWeight, IntoElement, ParentElement, Render, Styled, Task, Window, div,
    prelude::FluentBuilder, px, relative,
};

use crate::format::{self, MIDDLE_DOT};
use crate::model::{StepUsage, UsageAgent, UsageLine, UsageOrchestrator, UsageReport};
use crate::settings::{Loaded, failed_line, muted_line};
use crate::store::Store;
use crate::theme::{Palette, text};
use crate::ui::segments;

/// The periods the report covers, in days; none is all time.
const PERIODS: [Option<u32>; 4] = [Some(7), Some(30), Some(90), None];

pub struct UsageView {
    store: Entity<Store>,
    period: usize,
    /// Cleared on each new read: the figures of one period never show under another.
    report: Loaded<UsageReport>,
    reading: Task<()>,
}

/// Every token counted at face value, as the daemon ranks them: no price weighs one kind against another.
fn total_tokens(usage: &StepUsage) -> u64 {
    usage.input_tokens + usage.output_tokens + usage.cache_read_tokens + usage.cache_write_tokens
}

fn token_kinds(usage: &StepUsage) -> [(String, u64); 4] {
    [
        (tr!("Entrée", "Input"), usage.input_tokens),
        (tr!("Sortie", "Output"), usage.output_tokens),
        (tr!("Lecture cache", "Cache read"), usage.cache_read_tokens),
        (tr!("Écriture cache", "Cache write"), usage.cache_write_tokens),
    ]
}

fn joined(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().collect::<Vec<_>>().join(&format!(" {MIDDLE_DOT} "))
}

fn token_detail(usage: &StepUsage) -> String {
    joined(token_kinds(usage).map(|(kind, count)| format!("{kind} {}", format::tokens(count))))
}

fn time(milliseconds: u64) -> String {
    format::duration(milliseconds.cast_signed())
}

fn section(title: String) -> Div {
    div().flex().flex_col().gap_2().child(
        div()
            .text_size(text::LABEL)
            .font_weight(FontWeight::MEDIUM)
            .child(title),
    )
}

fn detail(text: String, palette: &Palette) -> Div {
    div()
        .text_size(text::TINY)
        .text_color(palette.muted_foreground)
        .child(text)
}

fn counted(label: String, count: u64) -> Div {
    div()
        .flex()
        .items_baseline()
        .justify_between()
        .gap_4()
        .text_size(text::SMALL)
        .child(div().min_w_0().font_weight(FontWeight::MEDIUM).child(label))
        .child(div().flex_none().child(format::tokens(count)))
}

fn no_line(palette: &Palette) -> Div {
    muted_line(
        tr!("Aucun agent sur cette période.", "No agent over this period."),
        palette,
    )
}

/// Lines of one breakdown, each with a bar measured against the one that consumed the most.
fn breakdown(title: String, lines: &[UsageLine], palette: &Palette) -> Div {
    let largest = lines
        .iter()
        .map(|line| total_tokens(&line.totals.tokens))
        .max()
        .unwrap_or_default();
    section(title)
        .when(lines.is_empty(), |section| section.child(no_line(palette)))
        .children(lines.iter().map(|line| {
            let total = total_tokens(&line.totals.tokens);
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(counted(line.label.clone(), total))
                .child(
                    div().h(px(6.0)).rounded(radius::MARK).bg(palette.secondary).child(
                        div()
                            .h_full()
                            .rounded(radius::MARK)
                            .bg(palette.foreground.opacity(0.6))
                            .w(relative(format::bar_share(total, largest))),
                    ),
                )
                .child(detail(token_detail(&line.totals.tokens), palette))
        }))
}

fn agent_row(agent: &UsageAgent, is_first: bool, palette: &Palette) -> Div {
    let (active, wait) = (time(agent.active_ms), time(agent.wait_ms));
    let about = [
        Some(agent.repo_name.clone()),
        agent.is_archived.then(|| tr!("Archivé", "Archived")),
        Some(tr!("actif {active}, attente {wait}", "active {active}, waiting {wait}")),
    ];
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .py_2()
        .when(!is_first, |row| row.border_t_1().border_color(palette.line))
        .child(counted(
            if agent.ticket_ref == agent.title {
                agent.title.clone()
            } else {
                format!("{} {}", agent.ticket_ref, agent.title)
            },
            total_tokens(&agent.tokens),
        ))
        .child(detail(joined(about.into_iter().flatten()), palette))
        .child(detail(token_detail(&agent.tokens), palette))
}

fn orchestrator(usage: &UsageOrchestrator, palette: &Palette) -> Div {
    let (count, took) = (usage.run_count, time(usage.duration_ms));
    let about = [
        format!("{} tokens", format::tokens(total_tokens(&usage.tokens))),
        if count == 1 {
            tr!("1 passage", "1 run")
        } else {
            tr!("{count} passages", "{count} runs")
        },
        tr!("durée {took}", "duration {took}"),
    ];
    section(tr!("Orchestrateur", "Orchestrator"))
        .child(muted_line(
            tr!(
                "Compris dans les totaux, les jours et les modèles ; absent des projets, des briques et des agents.",
                "Included in the totals, days and models; absent from projects, bricks and agents."
            ),
            palette,
        ))
        .child(div().text_size(text::SMALL).child(joined(about)))
        .child(detail(token_detail(&usage.tokens), palette))
}

fn tiles(report: &UsageReport, palette: &Palette) -> Div {
    let totals = &report.totals;
    let figures = token_kinds(&totals.tokens)
        .map(|(kind, count)| (kind, format::tokens(count)))
        .into_iter()
        .chain([
            (
                tr!("Total des tokens", "Total tokens"),
                format::tokens(total_tokens(&totals.tokens)),
            ),
            (tr!("Temps actif", "Active time"), time(totals.active_ms)),
            (tr!("Temps d'attente", "Waiting time"), time(totals.wait_ms)),
            ("Agents".to_owned(), totals.agent_count.to_string()),
        ]);
    div()
        .grid()
        .grid_cols(4)
        .gap_2()
        .children(figures.map(|(label, value)| {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .rounded(radius::CONTROL)
                .bg(palette.secondary.opacity(0.5))
                .px_3()
                .py_2()
                .child(muted_line(label, palette))
                .child(
                    div()
                        .text_size(text::HEADING)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(value),
                )
        }))
}

fn full_report(report: &UsageReport, palette: &Palette) -> Div {
    let days: Vec<_> = report
        .days
        .iter()
        .map(|day| UsageLine {
            label: format::usage_day(&day.key),
            ..day.clone()
        })
        .collect();
    let count = report.steps_without_usage;
    let without_usage = match count {
        0 => None,
        1 => Some(tr!(
            "Les tokens d'une étape n'ont pas pu être lus : son temps compte, pas ses tokens.",
            "The tokens of one step could not be read: its time counts, its tokens do not."
        )),
        _ => Some(tr!(
            "Les tokens de {count} étapes n'ont pas pu être lus : leur temps compte, pas leurs tokens.",
            "The tokens of {count} steps could not be read: their time counts, their tokens do not."
        )),
    };
    let agents = report
        .top_agents
        .iter()
        .enumerate()
        .map(|(index, agent)| agent_row(agent, index == 0, palette));
    div()
        .flex()
        .flex_col()
        .gap_6()
        .child(tiles(report, palette))
        .children(without_usage.map(|text| muted_line(text, palette).text_color(palette.subtle)))
        .child(breakdown(tr!("Tokens par jour", "Tokens per day"), &days, palette))
        .child(breakdown(
            tr!("Tokens par modèle", "Tokens per model"),
            &report.models,
            palette,
        ))
        .child(breakdown(
            tr!("Tokens par projet", "Tokens per project"),
            &report.projects,
            palette,
        ))
        .child(breakdown(
            tr!("Tokens par brique", "Tokens per brick"),
            &report.bricks,
            palette,
        ))
        .child(
            section(tr!("Agents qui ont consommé le plus", "Agents that consumed the most"))
                .when(report.top_agents.is_empty(), |section| section.child(no_line(palette)))
                .child(div().children(agents)),
        )
        .child(orchestrator(&report.orchestrator, palette))
}

impl UsageView {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            store,
            period: 0,
            report: Loaded::Loading,
            reading: Task::ready(()),
        };
        view.read(cx);
        view
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.report = Loaded::Loading;
        cx.notify();
        let path = match PERIODS[self.period] {
            Some(days) => format!("{}?days={days}", routes::USAGE),
            None => routes::USAGE.to_owned(),
        };
        let answer = self.store.read(cx).request(cx, move |client| client.get(&path));
        // Replacing the read before drops its answer.
        self.reading = cx.spawn(async move |this, cx| {
            let report = answer.await.map_or(Loaded::Failed, Loaded::Read);
            let _ = this.update(cx, |this, cx| {
                this.report = report;
                cx.notify();
            });
        });
    }
}

impl Render for UsageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let periods = PERIODS.map(|period| match period {
            Some(days) => tr!("{days} jours", "{days} days"),
            None => tr!("Tout", "All time"),
        });
        let content = match &self.report {
            Loaded::Loading => muted_line(tr!("Chargement de l'usage...", "Loading the usage..."), &palette),
            Loaded::Failed => failed_line(
                tr!(
                    "L'usage n'a pas pu être lu. Le daemon répond-il ?",
                    "The usage could not be read. Is the daemon answering?"
                ),
                &palette,
                cx.listener(|this, _, _, cx| this.read(cx)),
            ),
            Loaded::Read(report) if report.days.is_empty() => muted_line(
                tr!("Rien de compté sur cette période.", "Nothing counted over this period."),
                &palette,
            ),
            Loaded::Read(report) => full_report(report, &palette),
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_2()
                    .border_b_1()
                    .border_color(palette.line)
                    .px_6()
                    .py_3()
                    .child(segments("period", tr!("Période", "Period"), periods, Some(self.period), cx.listener(|this, picked: &usize, _, cx| {
                        this.period = *picked;
                        this.read(cx);
                    })))
                    .child(muted_line(
                        tr!(
                            "Sont comptés l'orchestrateur et les étapes terminées des agents. Les étapes en cours, sautées ou interrompues et les sessions rouvertes après la fin d'un workflow ne le sont pas. Les jours sont ceux de cette machine.",
                            "Counts the orchestrator and the finished steps of the agents. Running, skipped or interrupted steps and sessions reopened after the end of a workflow are not counted. Days are those of this machine."
                        ),
                        &palette,
                    )),
            )
            .child(div().px_6().py_4().child(content))
    }
}
