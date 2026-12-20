// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The board as a canvas, one row per agent and a frame around the agents of each feature: pan by
//! dragging or scrolling, zoom by pinch or ctrl + wheel.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, Bounds, Context, Div, Entity, FontWeight, HighlightStyle, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, PinchEvent, Pixels, Point, Render, ScrollDelta, ScrollEvent,
    SharedString, Stateful, StatefulInteractiveElement, Styled, StyledText, Subscription, Window, canvas, div, point,
    prelude::FluentBuilder, px,
};

use crate::board::{
    BoardGroup, BoardLayout, COLUMN_GAP, COLUMN_WIDTH, FRAME_HEADER_HEIGHT, LOOP_BAND_HEIGHT, LOOP_CELL_GAP,
    LOOP_PADDING, LOOP_TOP_OFFSET, Viewport, count_with, group_rows, layout_board, loop_width,
};
use crate::card_effects::{self, card_effects};
use crate::format;
use crate::frames;
use crate::icons::{self, icon};
use crate::merge_requests;
use crate::model::{AgentStatus, AgentStepView, AgentView, BrickSummary, StepState};
use crate::points::{PointCloud, SharedCloud, point_cloud, status_look};
use crate::recap::{pass_label, pipeline_dot, step_recap, tokens_title, workflow_summary};
use crate::store::{Store, animation_now};
use crate::theme::{MONO_FONT, Palette};
use crate::ui::{ButtonLook, KeyboardStop as _, button, call_button, dot, icon_button, is_still, popover, tip};
use crate::workflow::{
    IterationState, LoopIteration, PassReason, RowItem, WorkflowLoop, active_ms, current_step, elapsed_label,
    group_loops, pass_reason, weighted_tokens,
};

const CARD_HEIGHT: f32 = 104.0;
const ROW_HEADER_HEIGHT: f32 = 24.0;
const ROW_HEADER_GAP: f32 = 8.0;
const DOT_GAP: f32 = 20.0;
const ZOOM_STEP: f32 = 1.2;
/// Rows are drawn a little before they enter the canvas: a halo and a popover reach out of them.
const ROW_OVERSCAN: f32 = 12.0;
const CARD_ENTRY_MS: f64 = 300.0;
const ZOOM_MS: f64 = 150.0;
const SHOW_ALL_MS: f64 = 200.0;

/// How the status of a card moves: its cloud, and when it last changed.
struct CardMotion {
    status: AgentStatus,
    changed_at: Option<f64>,
    cloud: SharedCloud,
    /// The step the card stands on, and since when: it fades in at each new place.
    step_id: Option<String>,
    placed_at: f64,
}

impl CardMotion {
    fn entry(&self, now: f64) -> f32 {
        ((now - self.placed_at) / CARD_ENTRY_MS).clamp(0.0, 1.0) as f32
    }
}

/// A change of the view asked by a button, which the eye can follow.
#[derive(Clone, Copy)]
struct Glide {
    from: Viewport,
    to: Viewport,
    started_at: f64,
    duration_ms: f64,
}

impl Glide {
    /// The view at `now`, and whether it is the last one.
    fn at(self, now: f64) -> (Viewport, bool) {
        let progress = ((now - self.started_at) / self.duration_ms).clamp(0.0, 1.0) as f32;
        (
            self.from.toward(self.to, 1.0 - (1.0 - progress).powi(3)),
            progress >= 1.0,
        )
    }
}

/// The pass of a loop the master chose to see, kept until the loop moves on.
struct LoopChoice {
    follow_key: String,
    pass_id: String,
}

pub struct BoardView {
    store: Entity<Store>,
    /// None until the size of the board is known: the first view is then anchored on it.
    viewport: Option<Viewport>,
    glide: Option<Glide>,
    canvas: Rc<Cell<Bounds<Pixels>>>,
    drag_from: Option<Point<Pixels>>,
    collapsed: HashSet<String>,
    motions: HashMap<String, CardMotion>,
    loop_choices: HashMap<String, LoopChoice>,
    open_popover: Option<String>,
    /// The agent whose archiving waits for a second click.
    confirming_archive: Option<String>,
    on_archives: OpenArchives,
    _escape: Subscription,
}

type OpenArchives = Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>;

/// What every piece of a row needs to draw itself.
struct Scene<'a> {
    palette: Palette,
    zoom: f32,
    now: f64,
    bricks: &'a [BrickSummary],
}

impl Scene<'_> {
    fn z(&self, length: f32) -> Pixels {
        px(length * self.zoom)
    }
}

fn status_note(status: AgentStatus) -> Option<String> {
    match status {
        AgentStatus::Working => None,
        AgentStatus::Waiting => Some(tr!("Vous attend", "Waiting for you")),
        AgentStatus::Blocked => Some(tr!("Bloqué", "Blocked")),
        AgentStatus::Done => Some(tr!("Terminé", "Done")),
    }
}

/// What a pass reported, in the words of its loop: problems for a review, feedback for a watch.
fn count_label(count: u32, is_watch: bool) -> String {
    match (is_watch, count) {
        (true, 0 | 1) => tr!("{count} retour", "{count} piece of feedback"),
        (true, _) => tr!("{count} retours", "{count} pieces of feedback"),
        (false, 0 | 1) => tr!("{count} problème", "{count} finding"),
        (false, _) => tr!("{count} problèmes", "{count} findings"),
    }
}

/// Why a pass ran, none when the one before reported nothing to run it for.
fn reason_label(reason: &PassReason) -> Option<String> {
    let (count, is_watch) = match *reason {
        PassReason::Findings(count) => (count, false),
        PassReason::Feedback {
            is_pipeline_failed,
            has_threads,
            count,
        } => {
            let causes: Vec<_> = [
                is_pipeline_failed.then(|| tr!("pipeline en échec", "pipeline failed")),
                has_threads.then(|| tr!("commentaires en attente", "threads waiting")),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !causes.is_empty() {
                return Some(causes.join(", "));
            }
            (count, true)
        }
    };
    let counted = count_label(count.filter(|count| *count > 0)?, is_watch);
    Some(tr!("Relancée : {counted}", "Run again: {counted}"))
}

impl BoardView {
    pub fn new(
        store: Entity<Store>,
        on_archives: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let board = cx.weak_entity();
        // A popover does not take the focus: the key is read wherever the focus is.
        let escape = cx.intercept_keystrokes(move |event, _, cx| {
            if event.keystroke.key == "escape" {
                let is_closed = board.update(cx, |board, cx| {
                    let is_open = board.open_popover.take().is_some();
                    if is_open {
                        cx.notify();
                    }
                    is_open
                });
                if is_closed.unwrap_or(false) {
                    cx.stop_propagation();
                }
            }
        });
        Self {
            store,
            viewport: None,
            glide: None,
            canvas: Rc::default(),
            drag_from: None,
            collapsed: HashSet::new(),
            motions: HashMap::new(),
            loop_choices: HashMap::new(),
            open_popover: None,
            confirming_archive: None,
            on_archives: Rc::new(on_archives),
            _escape: escape,
        }
    }

    fn canvas_size(&self) -> (f32, f32) {
        let size = self.canvas.get().size;
        (size.width.into(), size.height.into())
    }

    fn change_view(&mut self, change: impl FnOnce(Viewport) -> Viewport, cx: &mut Context<Self>) {
        self.glide = None;
        self.viewport = self.viewport.map(change);
        cx.notify();
    }

    fn glide_to(&mut self, duration_ms: f64, change: impl FnOnce(Viewport) -> Viewport, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            return self.change_view(change, cx);
        }
        if let Some(from) = self.viewport {
            // A second click adds to the first, which may still be on its way.
            let to = change(self.glide.map_or(from, |glide| glide.to));
            self.glide = Some(Glide {
                from,
                to,
                started_at: animation_now(),
                duration_ms,
            });
            cx.notify();
        }
    }

    /// Settles the view on whole pixels, where text is sharp.
    fn settle(&mut self) {
        self.drag_from = None;
        if let Some(viewport) = &mut self.viewport {
            viewport.x = viewport.x.round();
            viewport.y = viewport.y.round();
        }
    }

    fn zoom_from_center(&mut self, factor: f32, cx: &mut Context<Self>) {
        let (width, height) = self.canvas_size();
        self.glide_to(ZOOM_MS, |view| view.zoomed_at(factor, width / 2.0, height / 2.0), cx);
    }

    fn show_all(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let groups = group_rows(&store.factory.agents);
        let bounds = layout_board(&groups, &self.collapsed, &store.factory.bricks).bounds;
        let (width, height) = self.canvas_size();
        self.glide_to(SHOW_ALL_MS, |_| Viewport::fitting(bounds, width, height), cx);
    }

    fn on_canvas(&self, position: Point<Pixels>) -> (f32, f32) {
        let local = position - self.canvas.get().origin;
        (local.x.into(), local.y.into())
    }

    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = match event.delta {
            ScrollDelta::Pixels(delta) => delta,
            ScrollDelta::Lines(lines) => point(px(lines.x * 20.0), px(lines.y * 20.0)),
        };
        let (x, y) = (f32::from(delta.x), f32::from(delta.y));
        if event.modifiers.control || event.modifiers.platform {
            let (at_x, at_y) = self.on_canvas(event.position);
            self.change_view(|view| view.zoomed_at((y * 0.005).exp2(), at_x, at_y), cx);
        } else {
            self.change_view(|view| view.panned(x, y), cx);
        }
    }

    fn pinch(&mut self, event: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (x, y) = self.on_canvas(event.position);
        self.change_view(|view| view.zoomed_at(1.0 + event.delta, x, y), cx);
    }

    fn start_drag(&mut self, event: &MouseDownEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag_from = Some(event.position);
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !event.dragging() {
            self.drag_from = None;
            return;
        }
        if let Some(from) = self.drag_from.replace(event.position) {
            let moved = event.position - from;
            self.change_view(|view| view.panned(moved.x.into(), moved.y.into()), cx);
        }
    }

    /// The motion of an agent's card, following its status; the first one seen does not flash.
    fn follow_status(&mut self, agent: &AgentView, now: f64) {
        let motion = self.motions.entry(agent.id.clone()).or_insert_with(|| CardMotion {
            status: agent.status,
            changed_at: None,
            cloud: PointCloud::for_status(agent.status),
            step_id: current_step(agent).map(|step| step.id.clone()),
            placed_at: now,
        });
        let step_id = current_step(agent).map(|step| &step.id);
        if motion.step_id.as_ref() != step_id {
            motion.step_id = step_id.cloned();
            motion.placed_at = now;
        }
        if motion.status != agent.status {
            motion.status = agent.status;
            motion.changed_at = Some(now);
            motion.cloud.borrow_mut().set_look(status_look(agent.status));
        }
    }

    fn toggle_popover(&mut self, key: &str, cx: &mut Context<Self>) {
        self.confirming_archive = None;
        self.open_popover = (self.open_popover.as_deref() != Some(key)).then(|| key.to_owned());
        cx.notify();
    }

    fn recap_popover(
        &self,
        key: &str,
        agent: &Arc<AgentView>,
        step: &AgentStepView,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if self.open_popover.as_deref() != Some(key) {
            return None;
        }
        // Room to read what the step delivered; a step that handed nothing over keeps a narrow recap.
        let width = if step.delivered.is_empty() { 288.0 } else { 512.0 };
        let content = step_recap(agent, step, &self.store, cx);
        Some(popover(
            width,
            &Palette::of(cx),
            cx,
            |board: &mut Self, _| board.open_popover = None,
            content,
        ))
    }

    fn agent_card(&self, agent: &Arc<AgentView>, scene: &Scene<'_>, cx: &Context<Self>) -> AnyElement {
        let palette = &scene.palette;
        let store = self.store.read(cx);
        let tone = palette.tone(agent.status);
        let is_dimmed = store.filter.is_some_and(|filter| filter != agent.status);
        let step = current_step(agent);
        // Only the card that closes a finished workflow says so: its report is lost among the steps.
        let has_report = step.is_none() && agent.report.is_some();
        // Launched without a title, an agent carries its reference as one: saying it twice tells nothing.
        let title = (agent.title != agent.ticket_ref).then_some(&agent.title);
        let reason = agent
            .status_reason
            .as_ref()
            .filter(|_| agent.status == AgentStatus::Blocked)
            .or(title);
        let motion = self.motions.get(&agent.id);
        let tint = match agent.status {
            AgentStatus::Done => 0.04,
            AgentStatus::Working => 0.03,
            AgentStatus::Waiting | AgentStatus::Blocked => 0.06,
        };
        let reference_length = agent.ticket_ref.len();
        let heading = match title {
            Some(title) => format!("{} {title}", agent.ticket_ref),
            None => agent.ticket_ref.clone(),
        };
        let label = [
            Some(heading.clone()),
            step.map(|step| step.name.clone()),
            status_note(agent.status),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
        let reference_look = HighlightStyle {
            color: Some(palette.muted_foreground),
            ..HighlightStyle::default()
        };
        let top = div()
            .flex()
            .min_w_0()
            .h(scene.z(20.0))
            .items_center()
            .gap(scene.z(8.0))
            .children(step.map(|step| {
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(scene.z(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(step.name.clone()),
                    )
                    .children(pass_label(step.pass).map(|pass| {
                        div()
                            .flex_none()
                            .text_size(scene.z(12.0))
                            .text_color(palette.muted_foreground)
                            .child(pass)
                    }))
            }))
            .children(motion.map(|motion| {
                div()
                    .ml_auto()
                    .child(point_cloud(&motion.cloud, 24.0 * scene.zoom, scene.now, tone, tone))
            }));
        let middle = div().line_height(scene.z(18.0)).line_clamp(2).child(
            StyledText::new(heading)
                .with_highlights([(0..reference_length, reference_look)])
                .with_font_family_overrides([(0..reference_length, MONO_FONT.into())]),
        );
        let bottom = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(scene.z(6.0))
            .whitespace_nowrap()
            .text_size(scene.z(12.0))
            .line_height(scene.z(18.0))
            .children(status_note(agent.status).map(|note| {
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.tone_text(agent.status))
                    .child(note)
            }))
            .children(elapsed_label(agent, store.now).map(|elapsed| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.muted_foreground)
                    .child(elapsed)
            }))
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(scene.z(4.0))
                    .children(merge_request_chip(agent, scene))
                    .when(has_report, |chips| {
                        chips.child(
                            chip(scene)
                                .border_color(palette.foreground.opacity(0.25))
                                .font_weight(FontWeight::MEDIUM)
                                .child(icon(icons::REPORT, 12.0 * scene.zoom))
                                .child(tr!("Rapport", "Report")),
                        )
                    }),
            );
        let (hover_border, agent_id, store) = (palette.foreground.opacity(0.25), agent.id.clone(), self.store.clone());
        div()
            .id(SharedString::from(format!("card:{}", agent.id)))
            .relative()
            .flex()
            .flex_col()
            .justify_between()
            .w_full()
            .h(scene.z(CARD_HEIGHT))
            .rounded(scene.z(10.0))
            .border_1()
            .border_color(palette.tone_border(agent.status))
            .bg(palette.card.blend(tone.opacity(tint)))
            .p(scene.z(12.0))
            .text_size(scene.z(13.0))
            .text_color(palette.foreground)
            .opacity(if is_dimmed { 0.4 } else { 1.0 } * motion.map_or(1.0, |motion| motion.entry(scene.now)))
            .cursor_pointer()
            .on_click(move |event, _, cx| {
                if is_still(event) {
                    store.update(cx, |store, cx| store.open_agent(&agent_id, cx));
                }
            })
            .when(!is_dimmed, |card| {
                let changed_at = motion.and_then(|motion| motion.changed_at);
                card.keyboard_stop(palette)
                    .aria_label(label)
                    .hover(move |style| style.border_color(hover_border))
                    .child(card_effects(agent.status, tone, scene.zoom, scene.now, changed_at))
            })
            .when_some(reason.cloned(), |card, reason| card.tooltip(tip(reason)))
            .child(top)
            .child(middle)
            .child(bottom)
            .into_any_element()
    }

    fn finished_step(
        &self,
        agent: &Arc<AgentView>,
        step: &AgentStepView,
        scene: &Scene<'_>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = &scene.palette;
        let is_external = step.state == StepState::External;
        let key = format!("step:{}", step.id);
        let facts: Vec<_> = if is_external {
            vec![tr!("hors Atlas", "outside Atlas").into_any_element()]
        } else {
            let tokens = step.usage.as_ref().map(|usage| {
                div()
                    .id(SharedString::from(format!("tokens:{}", step.id)))
                    .tooltip(tip(tokens_title()))
                    .child(format::tokens(weighted_tokens(usage)))
                    .into_any_element()
            });
            [
                Some(tr!("Terminée", "Done").into_any_element()),
                active_ms(step).map(|took| format::duration(took).into_any_element()),
                tokens,
            ]
            .into_iter()
            .flatten()
            .collect()
        };
        let cell = div()
            .id(SharedString::from(key.clone()))
            .relative()
            .flex()
            .flex_col()
            .justify_between()
            .w_full()
            .h(scene.z(CARD_HEIGHT))
            .rounded(scene.z(10.0))
            .border_1()
            .border_color(palette.border)
            .bg(if palette.is_dark {
                palette.card
            } else {
                palette.background
            })
            .p(scene.z(12.0))
            .text_color(palette.muted_foreground)
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_baseline()
                    .gap(scene.z(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(scene.z(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.foreground)
                            .child(step.name.clone()),
                    )
                    .children(pass_label(step.pass).map(|pass| div().flex_none().text_size(scene.z(12.0)).child(pass))),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .gap(scene.z(6.0))
                    .whitespace_nowrap()
                    .text_size(scene.z(12.0))
                    .children(facts),
            );
        // Atlas measured nothing of a step done outside it: there is no recap to open.
        if is_external {
            return cell.into_any_element();
        }
        let hover_border = palette.foreground.opacity(0.25);
        cell.cursor_pointer()
            .keyboard_stop(palette)
            .hover(move |style| style.border_color(hover_border))
            .children(self.recap_popover(&key, agent, step, cx))
            .on_click(cx.listener(move |board, event, _, cx| {
                if is_still(event) {
                    board.toggle_popover(&key, cx);
                }
            }))
            .into_any_element()
    }

    fn step_cell(
        &self,
        agent: &Arc<AgentView>,
        step: &AgentStepView,
        scene: &Scene<'_>,
        cx: &Context<Self>,
    ) -> AnyElement {
        match step.state {
            StepState::Current => self.agent_card(agent, scene, cx),
            StepState::Done | StepState::External => self.finished_step(agent, step, scene, cx),
            StepState::Upcoming | StepState::Skipped => empty_slot(step, scene),
        }
    }

    fn pip(
        &self,
        agent: &AgentView,
        found: &WorkflowLoop<'_>,
        at: usize,
        follow_key: &str,
        scene: &Scene<'_>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = &scene.palette;
        let iteration = &found.iterations[at];
        let state = iteration.state();
        let is_held = matches!(agent.status, AgentStatus::Waiting | AgentStatus::Blocked);
        let base = pip_shape(scene);
        let look = match state {
            IterationState::Done => base
                .border_color(gpui_kit::transparent_black())
                .bg(palette.foreground)
                .text_color(palette.background),
            IterationState::Current if is_held => base
                .border_2()
                .border_color(palette.waiting)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.waiting_text),
            IterationState::Current => base
                .border_2()
                .border_color(palette.working)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.working),
            IterationState::Upcoming => base
                .border_dashed()
                .border_color(palette.slot)
                .text_color(palette.muted_foreground),
            IterationState::Skipped => base
                .border_dashed()
                .border_color(palette.slot)
                .text_color(palette.muted_foreground)
                .line_through(),
        };
        let word = match state {
            IterationState::Done => tr!("terminée", "done"),
            IterationState::Current if agent.status == AgentStatus::Waiting => tr!("en attente", "waiting"),
            IterationState::Current if agent.status == AgentStatus::Blocked => tr!("bloqué", "blocked"),
            IterationState::Current => tr!("en cours", "in progress"),
            IterationState::Upcoming => tr!("à venir", "upcoming"),
            IterationState::Skipped => tr!("retirée", "removed"),
        };
        let findings = iteration
            .pass
            .findings
            .filter(|_| state == IterationState::Done)
            .map(|count| format!(", {}", count_label(count, found.brick.is_watch)))
            .unwrap_or_default();
        let pass = iteration.pass.pass;
        let loop_id = found.iterations[0].pass.id.clone();
        let (follow_key, pass_id) = (follow_key.to_owned(), iteration.pass.id.clone());
        look.id(SharedString::from(format!("pip:{pass_id}")))
            .cursor_pointer()
            .keyboard_stop(palette)
            .tooltip(tip(tr!(
                "passe {pass}, {word}{findings}",
                "pass {pass}, {word}{findings}"
            )))
            .on_click(cx.listener(move |board, event, _, cx| {
                if is_still(event) {
                    let choice = LoopChoice {
                        follow_key: follow_key.clone(),
                        pass_id: pass_id.clone(),
                    };
                    board.loop_choices.insert(loop_id.clone(), choice);
                    cx.notify();
                }
            }))
            .child(pass.to_string())
    }

    /// Why the shown pass ran, opening what the one before it reported.
    fn loop_reason(
        &self,
        agent: &Arc<AgentView>,
        found: &WorkflowLoop<'_>,
        shown: &LoopIteration<'_>,
        previous: &LoopIteration<'_>,
        scene: &Scene<'_>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if previous.pass.state != StepState::Done || shown.state() == IterationState::Skipped {
            return None;
        }
        let palette = &scene.palette;
        let cause = pass_reason(previous, found.brick);
        let label = reason_label(&cause)?;
        let is_pipeline = matches!(
            cause,
            PassReason::Feedback {
                is_pipeline_failed: true,
                ..
            }
        );
        let key = format!("reason:{}", previous.pass.id);
        let hover_border = palette.foreground.opacity(0.25);
        Some(
            div()
                .id(SharedString::from(key.clone()))
                .relative()
                .ml_auto()
                .flex()
                .min_w_0()
                .items_center()
                .gap(scene.z(4.0))
                .rounded(scene.z(6.0))
                .border_1()
                .border_color(palette.border)
                .bg(palette.card)
                .px(scene.z(4.0))
                .py(scene.z(2.0))
                .text_color(palette.subtle)
                .cursor_pointer()
                .keyboard_stop(palette)
                .tooltip(tip(label.clone()))
                .hover(move |style| style.border_color(hover_border))
                .when(is_pipeline, |button| {
                    button.child(dot(7.0 * scene.zoom, palette.blocked))
                })
                .child(div().min_w_0().truncate().child(label))
                .children(self.recap_popover(&key, agent, previous.pass, cx))
                .on_click(cx.listener(move |board, event, _, cx| {
                    if is_still(event) {
                        board.toggle_popover(&key, cx);
                    }
                }))
                .into_any_element(),
        )
    }

    /// A loop of the workflow as one element of its row: the cells of one iteration, then a band with
    /// one pip per pass to show another iteration, and why the shown one ran.
    fn workflow_loop(
        &self,
        agent: &Arc<AgentView>,
        found: &WorkflowLoop<'_>,
        scene: &Scene<'_>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let palette = &scene.palette;
        let active_index = found.active_index();
        let active = &found.iterations[active_index];
        let is_held = matches!(agent.status, AgentStatus::Waiting | AgentStatus::Blocked);
        // The master's choice holds until the loop moves on, or the agent stops for them on its card.
        let follow_key = format!(
            "{}:{:?}:{is_held}:{:?}",
            active.pass.id,
            active.state(),
            is_held.then_some(agent.status)
        );
        let index = self
            .loop_choices
            .get(&found.iterations[0].pass.id)
            .filter(|choice| choice.follow_key == follow_key)
            .and_then(|choice| {
                found
                    .iterations
                    .iter()
                    .position(|iteration| iteration.pass.id == choice.pass_id)
            })
            .unwrap_or(active_index);
        let shown = &found.iterations[index];
        let last_pass = found
            .iterations
            .iter()
            .map(|iteration| iteration.pass.pass)
            .max()
            .unwrap_or(0);
        let reason = index
            .checked_sub(1)
            .and_then(|before| self.loop_reason(agent, found, shown, &found.iterations[before], scene, cx));
        let pips = (0..found.iterations.len()).map(|at| {
            self.pip(agent, found, at, &follow_key, scene, cx)
                .when(at == index, |pip| {
                    pip.child(
                        div()
                            .absolute()
                            .left(scene.z(4.0))
                            .right(scene.z(4.0))
                            .bottom(scene.z(-6.0))
                            .h(scene.z(2.0))
                            .rounded_full()
                            .bg(palette.foreground),
                    )
                })
                .into_any_element()
        });
        let unplanned = (last_pass + 1..=found.brick.max_passes.unwrap_or(0)).map(|pass| {
            pip_shape(scene)
                .border_dashed()
                .border_color(palette.slot)
                .text_color(palette.muted_foreground)
                .opacity(0.55)
                .child(pass.to_string())
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(scene.z(loop_width(found.column_count())))
            .rounded(scene.z(14.0))
            .border_1()
            .border_color(palette.border)
            .bg(palette.loop_box)
            .px(scene.z(LOOP_PADDING))
            .pt(scene.z(LOOP_PADDING))
            .child(
                div()
                    .flex()
                    .gap(scene.z(LOOP_CELL_GAP))
                    .pb(scene.z(LOOP_PADDING))
                    .children(found.cells(index).iter().map(|step| {
                        div()
                            .flex_none()
                            .w(scene.z(COLUMN_WIDTH))
                            .child(self.step_cell(agent, step, scene, cx))
                    })),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .h(scene.z(LOOP_BAND_HEIGHT))
                    .items_center()
                    .gap(scene.z(8.0))
                    .whitespace_nowrap()
                    .text_size(scene.z(12.0))
                    .text_color(palette.muted_foreground)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .max_w(gpui_kit::relative(0.35))
                            .items_center()
                            .gap(scene.z(6.0))
                            .text_size(scene.z(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.foreground)
                            .child(icon(icons::LOOP, 16.0 * scene.zoom))
                            .child(
                                div()
                                    .id(SharedString::from(format!("loop:{}", found.iterations[0].pass.id)))
                                    .min_w_0()
                                    .truncate()
                                    .tooltip(tip(found.brick.name.clone()))
                                    .child(found.brick.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("pips:{}", found.iterations[0].pass.id)))
                            .flex()
                            .flex_none()
                            .max_w(gpui_kit::relative(0.5))
                            .items_center()
                            .gap(scene.z(4.0))
                            .children(pips)
                            .children(unplanned),
                    )
                    .children(reason),
            )
            .into_any_element()
    }

    fn workflow_popover(&self, agent: &Arc<AgentView>, cx: &Context<Self>) -> AnyElement {
        let palette = Palette::of(cx);
        let store = self.store.read(cx);
        let key = format!("archive:{}", agent.id);
        let archive = |look| {
            let (agent_id, handle, key) = (agent.id.clone(), self.store.clone(), key.clone());
            let label = tr!("Archiver", "Archive");
            call_button(key.clone(), label, look, true, store, &palette, move |_, _, cx| {
                let agent_id = agent_id.clone();
                handle.update(cx, |store, cx| {
                    store.act(key.clone(), cx, move |client| client.agent_action(&agent_id, "archive"));
                });
            })
        };
        let is_confirming = self.confirming_archive.as_ref() == Some(&agent.id);
        let actions = if agent.status == AgentStatus::Done {
            archive(ButtonLook::Outline).into_any_element()
        } else if !is_confirming {
            let agent_id = agent.id.clone();
            let ask = cx.listener(move |board: &mut Self, _, _, cx| {
                board.confirming_archive = Some(agent_id.clone());
                cx.notify();
            });
            let label = tr!("Archiver", "Archive");
            button("ask-archive", label, ButtonLook::Outline, false, &palette, ask).into_any_element()
        } else {
            let cancel = cx.listener(|board: &mut Self, _, _, cx| {
                board.confirming_archive = None;
                cx.notify();
            });
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(tr!(
                    "La session sera fermée, un plan ou une validation en attente sera rejeté et le workflow quittera le board. La branche et le dossier sont conservés.",
                    "The session will be closed, a pending plan or approval rejected, and the workflow will leave the board. The branch and the folder are kept."
                ))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(button(
                            "cancel-archive",
                            tr!("Annuler", "Cancel"),
                            ButtonLook::Ghost,
                            false,
                            &palette,
                            cancel,
                        ))
                        .child(archive(ButtonLook::Primary)),
                )
                .into_any_element()
        };
        let content = workflow_summary(agent, &palette).child(
            div()
                .flex()
                .flex_col()
                .pt_3()
                .border_t_1()
                .border_color(palette.border)
                .child(actions),
        );
        popover(
            352.0,
            &palette,
            cx,
            |board: &mut Self, _| board.open_popover = None,
            content,
        )
    }

    fn row(&self, agent: &Arc<AgentView>, scene: &Scene<'_>, cx: &Context<Self>) -> Div {
        let palette = &scene.palette;
        let items = group_loops(&agent.steps, scene.bricks);
        let has_loop = items.iter().any(|item| matches!(item, RowItem::Loop(_)));
        let cell = || {
            div()
                .flex_none()
                .w(scene.z(COLUMN_WIDTH))
                .when(has_loop, |cell| cell.mt(scene.z(LOOP_TOP_OFFSET)))
        };
        let has_title = agent.title != agent.ticket_ref;
        let key = format!("workflow:{}", agent.id);
        let is_open = self.open_popover.as_ref() == Some(&key);
        let heading = div()
            .flex()
            .flex_none()
            .h(scene.z(ROW_HEADER_HEIGHT))
            .items_center()
            .gap(scene.z(8.0))
            .px(scene.z(2.0))
            .whitespace_nowrap()
            .text_size(scene.z(14.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                div()
                    .id(SharedString::from(key.clone()))
                    .relative()
                    .flex()
                    .flex_none()
                    .items_baseline()
                    .cursor_pointer()
                    .keyboard_stop(palette)
                    .hover(|style| style.underline())
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_size(scene.z(12.0))
                            .child(agent.ticket_ref.clone()),
                    )
                    .when(has_title, |title| title.child(format!(": {}", agent.title)))
                    .when(is_open, |title| title.child(self.workflow_popover(agent, cx)))
                    .on_click(cx.listener(move |board, event, _, cx| {
                        if is_still(event) {
                            board.toggle_popover(&key, cx);
                        }
                    })),
            )
            .children(std::iter::once(&agent.repo_name).chain(&agent.extra_repos).map(|name| {
                div()
                    .flex_none()
                    .rounded(scene.z(5.0))
                    .bg(palette.secondary)
                    .px(scene.z(6.0))
                    .py(scene.z(1.0))
                    .text_size(scene.z(11.0))
                    .line_height(scene.z(16.0))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(palette.subtle)
                    .child(name.clone())
            }));
        let cells = items.iter().map(|item| match item {
            RowItem::Loop(found) => self.workflow_loop(agent, found, scene, cx),
            RowItem::Step(step) => cell().child(self.step_cell(agent, step, scene, cx)).into_any_element(),
        });
        // No current step, so no card in the steps above: the agent closes its row.
        let closing = current_step(agent)
            .is_none()
            .then(|| cell().child(self.agent_card(agent, scene, cx)));
        div()
            .absolute()
            .flex()
            .flex_col()
            .gap(scene.z(ROW_HEADER_GAP))
            .child(heading)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(scene.z(COLUMN_GAP))
                    .children(cells)
                    .children(closing),
            )
    }

    fn feature_header(
        &self,
        group: &BoardGroup,
        is_collapsed: bool,
        scene: &Scene<'_>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let palette = &scene.palette;
        let feature = group.feature.as_ref()?;
        let count = |status| count_with(&group.agents, status);
        let (done, total) = (count(AgentStatus::Done), group.agents.len());
        let (waiting, blocked) = (count(AgentStatus::Waiting), count(AgentStatus::Blocked));
        let feature_id = feature.id.clone();
        let hover = palette.secondary;
        let progress = if done > 1 {
            tr!("{done} sur {total} terminés", "{done} of {total} done")
        } else {
            tr!("{done} sur {total} terminé", "{done} of {total} done")
        };
        let waiting_label = if waiting == 1 {
            tr!("1 vous attend", "1 waiting for you")
        } else {
            tr!("{waiting} vous attendent", "{waiting} waiting for you")
        };
        let blocked_label = if blocked == 1 {
            tr!("1 bloqué", "1 blocked")
        } else {
            tr!("{blocked} bloqués", "{blocked} blocked")
        };
        Some(
            div()
                .flex()
                .h(scene.z(FRAME_HEADER_HEIGHT))
                .items_center()
                .gap(scene.z(12.0))
                .px(scene.z(12.0))
                .child(
                    div()
                        .id(SharedString::from(format!("feature:{feature_id}")))
                        .flex()
                        .min_w_0()
                        .h(scene.z(40.0))
                        .items_center()
                        .gap(scene.z(8.0))
                        .rounded(scene.z(10.0))
                        .px(scene.z(8.0))
                        .cursor_pointer()
                        .keyboard_stop(palette)
                        .aria_expanded(!is_collapsed)
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |board, event, _, cx| {
                            if is_still(event) {
                                if !board.collapsed.remove(&feature_id) {
                                    board.collapsed.insert(feature_id.clone());
                                }
                                cx.notify();
                            }
                        }))
                        .child(div().text_color(palette.subtle).child(icon(
                            if is_collapsed {
                                icons::CHEVRON_RIGHT
                            } else {
                                icons::CHEVRON_DOWN
                            },
                            14.0 * scene.zoom,
                        )))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(scene.z(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(feature.title.clone()),
                        )
                        .children(feature.epic_ref.clone().map(|epic| {
                            div()
                                .flex_none()
                                .font_family(MONO_FONT)
                                .text_size(scene.z(12.0))
                                .text_color(palette.subtle)
                                .child(epic)
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(scene.z(12.0))
                        .text_size(scene.z(12.0))
                        .child(
                            div().flex().gap(scene.z(4.0)).children(
                                group
                                    .agents
                                    .iter()
                                    .map(|agent| dot(7.0 * scene.zoom, palette.tone(agent.status))),
                            ),
                        )
                        .child(div().text_color(palette.muted_foreground).child(progress))
                        .when(waiting > 0, |line| {
                            line.child(div().text_color(palette.waiting_text).child(waiting_label))
                        })
                        .when(blocked > 0, |line| {
                            line.child(div().text_color(palette.blocked_text).child(blocked_label))
                        }),
                ),
        )
    }

    fn controls(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let group = || {
            div()
                .absolute()
                .bottom_4()
                .flex()
                .gap(px(2.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(palette.border)
                .bg(palette.background)
                .p_1()
                .occlude()
        };
        let on_archives = Rc::clone(&self.on_archives);
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .child(
                group()
                    .left_4()
                    .child(icon_button(
                        "zoom-in",
                        icons::ZOOM_IN,
                        14.0,
                        40.0,
                        tr!("Zoomer", "Zoom in"),
                        palette,
                        cx.listener(|board, _, _, cx| board.zoom_from_center(ZOOM_STEP, cx)),
                    ))
                    .child(icon_button(
                        "zoom-out",
                        icons::ZOOM_OUT,
                        14.0,
                        40.0,
                        tr!("Dézoomer", "Zoom out"),
                        palette,
                        cx.listener(|board, _, _, cx| board.zoom_from_center(1.0 / ZOOM_STEP, cx)),
                    ))
                    .child(icon_button(
                        "show-all",
                        icons::SHOW_ALL,
                        14.0,
                        40.0,
                        tr!("Tout afficher", "Show all"),
                        palette,
                        cx.listener(|board, _, _, cx| board.show_all(cx)),
                    )),
            )
            .child(group().right_4().child(icon_button(
                "archives",
                icons::ARCHIVES,
                14.0,
                40.0,
                tr!("Archives", "Archives"),
                palette,
                move |_, window, cx| on_archives(window, cx),
            )))
    }

    /// Whether a card in sight still moves: at rest, the board draws nothing.
    fn has_motion(&self, layout: &BoardLayout, view: Viewport, filter: Option<AgentStatus>, now: f64) -> bool {
        let (width, height) = self.canvas_size();
        layout
            .rows
            .iter()
            .filter(|row| view.shows(row.rect, width, height))
            .filter_map(|row| self.motions.get(&row.agent.id))
            .any(|motion| {
                let is_dimmed = filter.is_some_and(|filter| filter != motion.status);
                motion.cloud.borrow().is_moving(now)
                    || motion.entry(now) < 1.0
                    || (!is_dimmed && card_effects::is_moving(motion.status, now, motion.changed_at))
            })
    }
}

fn chip(scene: &Scene<'_>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(scene.z(4.0))
        .rounded(scene.z(5.0))
        .border_1()
        .border_color(scene.palette.border)
        .px(scene.z(6.0))
        .py(scene.z(1.0))
        .text_size(scene.z(11.0))
        .line_height(scene.z(16.0))
}

/// At a glance: the pipeline that needs the eye most, and the threads waiting.
fn merge_request_chip(agent: &AgentView, scene: &Scene<'_>) -> Option<Div> {
    let requests = &agent.merge_requests;
    let pipeline = merge_requests::worst_pipeline(requests)?;
    let pending: u32 = requests.iter().map(|request| request.pending_threads).sum();
    let reference = match requests.as_slice() {
        [only] => merge_requests::number(only).unwrap_or_else(|| "MR".to_owned()),
        several => format!("{} MR", several.len()),
    };
    let palette = &scene.palette;
    Some(
        chip(scene)
            .text_color(palette.subtle)
            .child(pipeline_dot(pipeline, 8.0 * scene.zoom, palette))
            .child(div().font_family(MONO_FONT).child(reference))
            .when(pending > 0, |chip| {
                chip.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(scene.z(2.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.foreground)
                        .child(icon(icons::THREAD, 12.0 * scene.zoom))
                        .child(pending.to_string()),
                )
            }),
    )
}

fn pip_shape(scene: &Scene<'_>) -> Div {
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(scene.z(20.0))
        .min_w(scene.z(20.0))
        .rounded_full()
        .border_1()
        .px(scene.z(6.0))
        .text_size(scene.z(11.0))
        .line_height(scene.z(11.0))
        .font_weight(FontWeight::MEDIUM)
}

fn empty_slot(step: &AgentStepView, scene: &Scene<'_>) -> AnyElement {
    div()
        .flex()
        .h(scene.z(CARD_HEIGHT))
        .items_start()
        .gap(scene.z(8.0))
        .rounded(scene.z(10.0))
        .border_1()
        .border_dashed()
        .border_color(scene.palette.slot)
        .p(scene.z(12.0))
        .text_size(scene.z(13.0))
        .text_color(scene.palette.subtle)
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(step.state == StepState::Skipped, |name| name.line_through())
                .child(step.name.clone()),
        )
        .children(pass_label(step.pass).map(|pass| div().flex_none().text_size(scene.z(12.0)).child(pass)))
        .into_any_element()
}

/// The dots of the canvas, which follow the view; `seen` remembers where the canvas stands.
fn ground(view: Viewport, palette: &Palette, seen: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement + use<> {
    let color = palette.board_dot;
    canvas(
        move |bounds, _, _| seen.set(bounds),
        move |bounds, (), window, _| {
            let gap = DOT_GAP * view.zoom;
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let mut y = view.y.rem_euclid(gap);
            while y < height {
                let mut x = view.x.rem_euclid(gap);
                while x < width {
                    let at = bounds.origin + point(px(x), px(y));
                    crate::points::paint_dot(at, 0.5 * view.zoom, color, window);
                    x += gap;
                }
                y += gap;
            }
        },
    )
    .absolute()
    .inset_0()
}

impl Render for BoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = animation_now();
        if let Some(glide) = self.glide {
            let (view, is_over) = glide.at(now);
            self.viewport = Some(view);
            if is_over {
                self.glide = None;
                self.settle();
            }
        }
        let store = self.store.clone();
        let agents = store.read(cx).factory.agents.clone();
        for agent in &agents {
            self.follow_status(agent, now);
        }
        self.motions.retain(|id, _| agents.iter().any(|agent| agent.id == *id));

        let palette = Palette::of(cx);
        let store = store.read(cx);
        let groups = group_rows(&agents);
        let layout = layout_board(&groups, &self.collapsed, &store.factory.bricks);
        let view = *self.viewport.get_or_insert(Viewport::initial(layout.bounds.x));
        let scene = Scene {
            palette,
            zoom: view.zoom,
            now,
            bricks: &store.factory.bricks,
        };
        let (width, height) = self.canvas_size();
        let is_shown = |rect: crate::board::Rect| {
            let reach = crate::board::Rect {
                x: rect.x - ROW_OVERSCAN,
                y: rect.y - ROW_OVERSCAN,
                width: rect.width + 2.0 * ROW_OVERSCAN,
                height: rect.height + 2.0 * ROW_OVERSCAN,
            };
            // Nothing has been measured before the first frame.
            width == 0.0 || view.shows(reach, width, height)
        };
        let place = |x: f32, y: f32| (px(view.x + x * view.zoom), px(view.y + y * view.zoom));
        let frames: Vec<_> = layout
            .frames
            .iter()
            .filter(|frame| is_shown(frame.rect))
            .map(|frame| {
                let (left, top) = place(frame.rect.x, frame.rect.y);
                div()
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(scene.z(frame.rect.width))
                    .h(scene.z(frame.rect.height))
                    .rounded(scene.z(16.0))
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.background.opacity(0.6))
                    .children(self.feature_header(&groups[frame.group], frame.is_collapsed, &scene, cx))
            })
            .collect();
        let rows: Vec<_> = layout
            .rows
            .iter()
            .filter(|row| is_shown(row.rect))
            .map(|row| {
                let (left, top) = place(row.rect.x, row.rect.y);
                self.row(&row.agent, &scene, cx).left(left).top(top)
            })
            .collect();
        let is_moving = self.glide.is_some() || self.has_motion(&layout, view, store.filter, now);
        let content: Stateful<Div> = div()
            .id("board")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(palette.board)
            .on_scroll(cx.listener(Self::scroll))
            .on_pinch(cx.listener(Self::pinch))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::start_drag))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|board, _, _, cx| {
                    board.settle();
                    cx.notify();
                }),
            )
            .child(ground(view, &palette, Rc::clone(&self.canvas)))
            .children(frames)
            .children(rows)
            .child(self.controls(&palette, cx));
        if is_moving && !cx.reduce_motion() {
            frames::request(window, cx);
        }
        content
    }
}
