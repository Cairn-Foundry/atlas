// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The session of an agent: its column on the left, then its plan, its report, its terminal or the recap of a step.

use std::sync::Arc;

use adret::components::navigation::Tabs;
use adret::components::window::ViewHeader;
use adret::metrics::space;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::format;
use crate::icons;
use crate::markdown::markdown;
use crate::model::{AgentReport, AgentStatus, AgentStepView, AgentView, PipelineState, StepState};
use crate::plan_panel::PlanPanel;
use crate::preferences::Preferences;
use crate::recap::{pass_label, step_recap};
use crate::store::Store;
use crate::terminal::TerminalView;
use crate::theme::{MONO_FONT, Palette, READING_WIDTH, text};
use crate::ui::{ButtonVariant, button, call_button, icon_button};

/// The step after which the master may go on without waiting for the threads.
const SKIPPABLE_BRICK: &str = "address-threads";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    Plan,
    Report,
    Terminal,
    /// The recap of a closed step picked in the timeline.
    Step,
}

/// A view made for one thing only, `key`: another thing gets a view of its own.
struct Keyed<V> {
    key: String,
    view: Entity<V>,
}

pub struct SessionView {
    pub(crate) store: Entity<Store>,
    agent_id: String,
    /// The pane the master picked, none until then.
    chosen_pane: Option<Pane>,
    selected_step_id: Option<String>,
    terminal: Option<Keyed<TerminalView>>,
    plan: Option<Keyed<PlanPanel>>,
    /// The merge requests whose pipeline failed, as last seen.
    failed_urls: Vec<String>,
    error: Option<String>,
    is_pending: bool,
    pub(crate) is_branch_copied: bool,
}

impl SessionView {
    pub fn new(store: Entity<Store>, agent_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&store, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        let mut session = Self {
            store,
            agent_id,
            chosen_pane: None,
            selected_step_id: None,
            terminal: None,
            plan: None,
            failed_urls: Vec::new(),
            error: None,
            is_pending: false,
            is_branch_copied: false,
        };
        session.follow(window, cx);
        session
    }

    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }

    fn agent(&self, cx: &Context<Self>) -> Option<Arc<AgentView>> {
        self.store.read(cx).factory.agent(&self.agent_id).cloned()
    }

    fn selected_step<'a>(&self, agent: &'a AgentView) -> Option<&'a AgentStepView> {
        let id = self.selected_step_id.as_ref()?;
        agent
            .steps
            .iter()
            .find(|step| step.id == *id && step.state == StepState::Done)
    }

    fn panes(&self, agent: &AgentView) -> Vec<Pane> {
        [
            agent.pending_plan.as_ref().map(|_| Pane::Plan),
            agent.report.as_ref().map(|_| Pane::Report),
            Some(Pane::Terminal),
            self.selected_step(agent).map(|_| Pane::Step),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The pane picked while it still exists, else a plan to decide on, else the report of a closed session.
    fn pane(&self, agent: &AgentView) -> Pane {
        if let Some(chosen) = self.chosen_pane.filter(|chosen| self.panes(agent).contains(chosen)) {
            chosen
        } else if agent.pending_plan.is_some() {
            Pane::Plan
        } else if agent.report.is_some() && agent.live_session_id.is_none() {
            Pane::Report
        } else {
            Pane::Terminal
        }
    }

    /// Opens what the pane shown needs and drops the rest: a terminal nobody sees keeps no connection.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(agent) = self.agent(cx) else { return };
        let failed_urls: Vec<_> = agent
            .merge_requests
            .iter()
            .filter(|request| request.pipeline == Some(PipelineState::Failed))
            .map(|request| request.url.clone())
            .collect();
        if failed_urls != self.failed_urls {
            // A pipeline that fails is never left hidden in a folded section.
            if !failed_urls.is_empty() && !Preferences::of(cx).is_merge_requests_open {
                Preferences::change(cx, |preferences| preferences.is_merge_requests_open = true);
            }
            self.failed_urls = failed_urls;
        }

        let session_id = agent
            .live_session_id
            .clone()
            .filter(|_| self.pane(&agent) == Pane::Terminal);
        if self.terminal.as_ref().map(|shown| &shown.key) != session_id.as_ref() {
            self.terminal = session_id.map(|key| Keyed {
                key,
                view: cx.new(|cx| TerminalView::new(&self.store, &self.agent_id, window, cx)),
            });
        }

        // Kept while another pane is shown: a comment being written must not be lost.
        let plan = agent
            .pending_plan
            .clone()
            .map(|plan| (format!("{}-{}", plan.step_id, plan.version), plan));
        if self.plan.as_ref().map(|shown| &shown.key) != plan.as_ref().map(|(key, _)| key) {
            self.plan = plan.map(|(key, plan)| Keyed {
                key,
                view: cx.new(|cx| PlanPanel::new(self.store.clone(), self.agent_id.clone(), plan, window, cx)),
            });
        }
    }

    fn choose(&mut self, pane: Option<Pane>, window: &mut Window, cx: &mut Context<Self>) {
        self.chosen_pane = pane;
        self.follow(window, cx);
        cx.notify();
    }

    pub(crate) fn select_step(&mut self, step_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_step_id = Some(step_id.to_owned());
        self.choose(Some(Pane::Step), window, cx);
    }

    /// The step whose recap is shown.
    pub(crate) fn shown_step_id(&self, agent: &AgentView) -> Option<&str> {
        self.selected_step_id
            .as_deref()
            .filter(|_| self.pane(agent) == Pane::Step)
    }

    fn run(&mut self, action: &'static str, failure: String, cx: &mut Context<Self>) {
        self.error = None;
        // A second click while the first call runs would be refused, and shown as a failure of the first.
        self.is_pending = true;
        cx.notify();
        let agent_id = self.agent_id.clone();
        let answer = self
            .store
            .read(cx)
            .request(cx, move |client| client.agent_action(&agent_id, action));
        cx.spawn(async move |this, cx| {
            let error = answer.await.err().map(|error| error.message_or(failure));
            let _ = this.update(cx, |this, cx| {
                this.error = error;
                this.is_pending = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// The top of the window while the session is open; none once its agent is gone.
    pub(crate) fn view_header(&self, cx: &Context<Self>) -> Option<ViewHeader> {
        let agent = self.agent(cx)?;
        let header = ViewHeader::new(agent.title.clone()).aside(self.actions(&agent, cx));
        let panes = self.panes(&agent);
        if panes.len() < 2 {
            return Some(header);
        }
        let labels: Vec<_> = panes.iter().map(|pane| self.pane_label(*pane, &agent)).collect();
        let shown = self.pane(&agent);
        let picked = panes.iter().position(|pane| *pane == shown).unwrap_or_default();
        let session = cx.entity();
        let tabs = Tabs::new("panes", tr!("Contenu de la session", "Session content"), labels, picked).on_change(
            move |index, window, cx| {
                session.update(cx, |session, cx| session.choose(Some(panes[index]), window, cx));
            },
        );
        Some(header.tabs(tabs))
    }

    fn pane_label(&self, pane: Pane, agent: &AgentView) -> String {
        match pane {
            Pane::Plan => tr!("Plan à valider", "Plan to review"),
            Pane::Report => tr!("Rapport", "Report"),
            Pane::Terminal => "Terminal".to_owned(),
            Pane::Step => self.selected_step(agent).map_or_else(String::new, |step| {
                pass_label(step.pass).map_or_else(|| step.name.clone(), |pass| format!("{}, {pass}", step.name))
            }),
        }
    }

    fn actions(&self, agent: &AgentView, cx: &Context<Self>) -> Div {
        let call = |action: &'static str, label: String, failure: String, look| {
            let on_click = cx.listener(move |this: &mut Self, _, _, cx| this.run(action, failure.clone(), cx));
            button(action, label, look, self.is_pending, on_click).on_glass()
        };
        let is_done = agent.status == AgentStatus::Done;
        let is_skippable = crate::workflow::current_step(agent).is_some_and(|step| step.brick_id == SKIPPABLE_BRICK);
        let main = if agent.live_session_id.is_some() {
            call(
                routes::AGENT_CLOSE,
                tr!("Fermer la session", "Close the session"),
                tr!("La fermeture n'a pas abouti.", "Closing did not work."),
                ButtonVariant::Outline,
            )
        } else {
            call(
                routes::AGENT_RESUME,
                tr!("Relancer", "Resume"),
                tr!("La relance n'a pas abouti.", "Resuming did not work."),
                if is_done {
                    ButtonVariant::Outline
                } else {
                    ButtonVariant::Primary
                },
            )
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(space::S2)
            .when(is_skippable, |actions| {
                actions.child(call(
                    routes::AGENT_SKIP_STEP,
                    tr!("Forcer l'étape suivante", "Force the next step"),
                    tr!(
                        "Impossible de forcer l'étape suivante.",
                        "Could not force the next step."
                    ),
                    ButtonVariant::Outline,
                ))
            })
            .child(main)
            .when(is_done, |actions| {
                let (key, agent_id) = (format!("archive:{}", agent.id), agent.id.clone());
                let (store, call_key) = (self.store.clone(), key.clone());
                let archive = call_button(
                    key,
                    tr!("Archiver", "Archive"),
                    ButtonVariant::Primary,
                    true,
                    self.store.read(cx),
                    move |_, _, cx| {
                        let agent_id = agent_id.clone();
                        store.update(cx, |store, cx| {
                            store.act(call_key.clone(), cx, move |client| {
                                client.agent_action(&agent_id, routes::AGENT_ARCHIVE)
                            });
                        });
                    },
                );
                actions.child(archive.on_glass())
            })
    }

    fn report(&self, agent: &AgentView, report: &AgentReport, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let time = format::message_time(&report.written_at, store.now);
        let id = format!("report:{}:{}", agent.id, report.written_at);
        let text = markdown(id, &report.markdown, &store.factory.agents, &[], &self.store);
        div()
            .id("report")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(px(820.0))
                    .px_8()
                    .pt_6()
                    .pb_12()
                    .child(
                        div()
                            .mb_4()
                            .text_size(text::SMALL)
                            .text_color(palette.muted_foreground)
                            .child(format!("{}, {time}", report.step_name)),
                    )
                    .child(text),
            )
            .into_any_element()
    }

    fn content(&self, agent: &Arc<AgentView>, pane: Pane, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        match (pane, &agent.report, self.selected_step(agent)) {
            (Pane::Plan, ..) => div()
                .size_full()
                .children(self.plan.as_ref().map(|plan| plan.view.clone()))
                .into_any_element(),
            (Pane::Report, Some(report), _) => self.report(agent, report, palette, cx),
            (Pane::Step, _, Some(step)) => div()
                .id(SharedString::from(format!("step:{}", step.id)))
                .size_full()
                .overflow_y_scroll()
                .child(
                    div()
                        .mx_auto()
                        .w_full()
                        .max_w(READING_WIDTH)
                        .px_8()
                        .pt_6()
                        .pb_12()
                        .child(div().flex().justify_end().child(icon_button(
                            "close-step",
                            icons::CLOSE,
                            tr!("Fermer le récapitulatif", "Close the recap"),
                            palette,
                            cx.listener(|this, _, window, cx| {
                                this.selected_step_id = None;
                                this.choose(None, window, cx);
                            }),
                        )))
                        .child(step_recap(agent, step, &self.store, cx)),
                )
                .into_any_element(),
            _ => div()
                .size_full()
                .bg(palette.terminal)
                .px_7()
                .pt_5()
                .pb_6()
                .map(|ground| match &self.terminal {
                    Some(terminal) => ground.child(terminal.view.clone()),
                    None => ground
                        .font_family(MONO_FONT)
                        .text_size(text::LABEL)
                        .line_height(px(21.0))
                        .text_color(palette.terminal_foreground.opacity(0.7))
                        .child(tr!(
                            "Session fermée. Relancer la rouvre là où elle s'est arrêtée.",
                            "Session closed. Resume reopens it where it stopped."
                        )),
                })
                .into_any_element(),
        }
    }
}

impl Render for SessionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let root = div().flex().size_full().min_w_0().bg(palette.background);
        // Archived while it was open: the shell is about to go back to the board.
        let Some(agent) = self.agent(cx) else { return root };
        let pane = self.pane(&agent);
        root.child(self.sidebar(&agent, &palette, cx)).child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .children(self.error.clone().map(|error| {
                    div()
                        .border_b_1()
                        .border_color(palette.line)
                        .px_7()
                        .py_2()
                        .text_size(text::SMALL)
                        .text_color(palette.blocked_text)
                        .child(error)
                }))
                .child(div().flex_1().min_h_0().child(self.content(&agent, pane, &palette, cx))),
        )
    }
}
