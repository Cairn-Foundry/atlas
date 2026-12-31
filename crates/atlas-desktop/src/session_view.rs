// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The session of an agent on the sheet: its header, its report, its terminal or the recap of a step, and
//! its workflow beside them.

use std::sync::Arc;

use adret::icon::IconName;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, div, prelude::FluentBuilder, px,
};

use crate::format;
use crate::icons;
use crate::markdown::markdown;
use crate::model::{AgentReport, AgentStatus, AgentStepView, AgentView, PipelineState, StepState};
use crate::preferences::Preferences;
use crate::recap::{pass_label, step_recap};
use crate::store::{Call, Store};
use crate::terminal::TerminalView;
use crate::theme::{Palette, READING_WIDTH, text};
use crate::thread_card::{agent_dot, agent_state, progress_text};
use crate::ui::{Pill, drag_area, empty_list, icon_button, pill, round_button, scrolling, segments};
use crate::workflow::elapsed_label;

/// The step after which the master may go on without waiting for the threads.
const SKIPPABLE_BRICK: &str = "address-threads";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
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
            agent.report.as_ref().map(|_| Pane::Report),
            Some(Pane::Terminal),
            self.selected_step(agent).map(|_| Pane::Step),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The pane picked while it still exists, else the report of a closed session.
    fn pane(&self, agent: &AgentView) -> Pane {
        if let Some(chosen) = self.chosen_pane.filter(|chosen| self.panes(agent).contains(chosen)) {
            chosen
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

    /// Who the agent is and where it stands, as the header of a thread does, with the way back to it.
    fn header(
        &self,
        agent: &AgentView,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let store = self.store.clone();
        let back = round_button(
            "back",
            IconName::CaretLeft,
            tr!("Revenir au channel", "Back to the channel"),
            36.0,
            palette,
            move |_, _, cx| store.update(cx, |store, cx| store.back_to_thread(cx)),
        );
        let elapsed = elapsed_label(agent, self.store.read(cx).now);
        let ticket = agent.ticket().unwrap_or_default().to_owned();
        let about = [progress_text(agent, elapsed.as_deref()), ticket];
        let about = about.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>();
        let name = div()
            .flex()
            .flex_1()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .truncate()
                    .text_size(text::HEADING)
                    .line_height(px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(agent.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(text::LABEL)
                    .line_height(px(17.0))
                    .text_color(palette.muted_foreground)
                    .child(agent_dot(agent.status, palette))
                    .children(agent_state(agent.status, palette))
                    .child(div().min_w_0().truncate().child(about.join(", "))),
            );
        let panes = self.panes(agent);
        let tabs = (panes.len() > 1).then(|| {
            let labels: Vec<_> = panes.iter().map(|pane| self.pane_label(*pane, agent)).collect();
            let shown = self.pane(agent);
            let picked = panes.iter().position(|pane| *pane == shown);
            let session = cx.entity();
            let name = tr!("Contenu de la session", "Session content");
            segments("panes", name, labels, picked, move |index, window, cx| {
                session.update(cx, |session, cx| session.choose(Some(panes[*index]), window, cx));
            })
        });
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .py(px(14.0))
            .pl_6()
            .pr_5()
            .border_b_1()
            .border_color(palette.line)
            .child(back)
            .child(name)
            .children(tabs.map(|tabs| div().flex_none().child(tabs)))
            .children(self.actions(agent, palette, cx));
        drag_area(bar, "session-header", window, cx)
    }

    fn actions(&self, agent: &AgentView, palette: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let call = |action: &'static str, label: String, failure: String, look| {
            let on_click = cx.listener(move |this: &mut Self, _, _, cx| this.run(action, failure.clone(), cx));
            pill(action, label, look, self.is_pending, palette, on_click).into_any_element()
        };
        let is_done = agent.status == AgentStatus::Done;
        let is_skippable = crate::workflow::current_step(agent).is_some_and(|step| step.brick_id == SKIPPABLE_BRICK);
        let skip = is_skippable.then(|| {
            call(
                routes::AGENT_SKIP_STEP,
                tr!("Forcer l'étape suivante", "Force the next step"),
                tr!(
                    "Impossible de forcer l'étape suivante.",
                    "Could not force the next step."
                ),
                Pill::Quiet,
            )
        });
        let main = if agent.live_session_id.is_some() {
            call(
                routes::AGENT_CLOSE,
                tr!("Arrêter l'agent", "Stop the agent"),
                tr!("L'arrêt n'a pas abouti.", "Stopping did not work."),
                Pill::Quiet,
            )
        } else {
            call(
                routes::AGENT_RESUME,
                tr!("Relancer", "Resume"),
                tr!("La relance n'a pas abouti.", "Resuming did not work."),
                if is_done { Pill::Quiet } else { Pill::Accent },
            )
        };
        let archive = is_done.then(|| {
            let (key, agent_id) = (format!("archive:{}", agent.id), agent.id.clone());
            let (store, call_key) = (self.store.clone(), key.clone());
            let state = self.store.read(cx).call(&key);
            let label = if matches!(state, Some(Call::Failed(_))) {
                tr!("Échec, réessayer", "Failed, retry")
            } else {
                tr!("Archiver", "Archive")
            };
            let is_disabled = matches!(state, Some(Call::Pending | Call::Done));
            let id = SharedString::from(key);
            pill(id, label, Pill::Accent, is_disabled, palette, move |_, _, cx| {
                let agent_id = agent_id.clone();
                store.update(cx, |store, cx| {
                    store.act(call_key.clone(), cx, move |client| {
                        client.agent_action(&agent_id, routes::AGENT_ARCHIVE)
                    });
                });
            })
            .into_any_element()
        });
        skip.into_iter().chain([main]).chain(archive).collect()
    }

    fn pane_label(&self, pane: Pane, agent: &AgentView) -> String {
        match pane {
            Pane::Report => tr!("Rapport", "Report"),
            Pane::Terminal => "Terminal".to_owned(),
            Pane::Step => self.selected_step(agent).map_or_else(String::new, |step| {
                pass_label(step.pass).map_or_else(|| step.name.clone(), |pass| format!("{}, {pass}", step.name))
            }),
        }
    }

    fn report(&self, agent: &AgentView, report: &AgentReport, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let time = format::message_time(&report.written_at, store.now);
        let id = format!("report:{}:{}", agent.id, report.written_at);
        let text = markdown(id, &report.markdown, &store.factory.agents, &[], &self.store);
        scrolling("report", div().size_full())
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
            (Pane::Report, Some(report), _) => self.report(agent, report, palette, cx),
            (Pane::Step, _, Some(step)) => scrolling(format!("step:{}", step.id), div().size_full())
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
            _ => match &self.terminal {
                Some(terminal) => div()
                    .size_full()
                    .rounded(px(24.0))
                    .bg(palette.terminal)
                    .px_6()
                    .py_5()
                    .child(terminal.view.clone())
                    .into_any_element(),
                None => div()
                    .flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(empty_list(
                        IconName::Terminal,
                        tr!("Agent arrêté", "Agent stopped"),
                        tr!(
                            "Relancer le reprend là où il en était.",
                            "Resume picks up where it was."
                        ),
                        palette,
                    ))
                    .into_any_element(),
            },
        }
    }
}

impl Render for SessionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        // Without a ground of its own: it would square the rounded corners of the sheet it lies on.
        let root = div().flex().flex_col().size_full().min_w_0();
        // Archived while it was open: the shell is about to go back to the thread.
        let Some(agent) = self.agent(cx) else { return root };
        let header = self.header(&agent, &palette, window, cx).into_any_element();
        let pane = self.pane(&agent);
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .children(self.error.clone().map(|error| {
                div()
                    .flex_none()
                    .px_8()
                    .pt_3()
                    .text_size(text::LABEL)
                    .text_color(palette.blocked_text)
                    .child(error)
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    // The side panel brings the margin between the two.
                    .when(pane == Pane::Terminal, |pane| pane.py_3().pl_3())
                    .child(self.content(&agent, pane, &palette, cx)),
            );
        root.child(header).child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(content)
                .child(self.sidebar(&agent, &palette, cx)),
        )
    }
}
