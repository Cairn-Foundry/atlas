// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! A merge request in a thread, followed live: where it stands, and the way to its page in Atlas.

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, Div, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::deliveries::labels::{is_approved, risk_bars, risk_label, subject};
use crate::factory::Factory;
use crate::merge_requests::{pipeline_label, reference, state_label};
use crate::model::{DeliveryView, FindingsState, MergeRequestState, MergeRequestView, PipelineState};
use crate::recap::pipeline_dot;
use crate::store::Store;
use crate::theme::{Palette, text};
use crate::thread_card::frame;
use crate::ui::{KeyboardStop as _, disc};

/// What Atlas knows of a merge request: its sheet as long as it is open, and what its agent keeps.
#[derive(Clone, Copy)]
struct Known<'a> {
    delivery: Option<&'a DeliveryView>,
    request: Option<&'a MergeRequestView>,
}

impl<'a> Known<'a> {
    fn of(url: &str, agent_id: Option<&str>, factory: &'a Factory) -> Self {
        let agent = agent_id.and_then(|id| factory.known_agent(id));
        let request = agent.and_then(|agent| agent.merge_requests.iter().find(|request| request.url == url));
        Self {
            delivery: factory.deliveries.iter().find(|delivery| delivery.url == url),
            request,
        }
    }

    fn state(self) -> Option<MergeRequestState> {
        // What its agent keeps outlives the sheet: it tells the end.
        self.request
            .and_then(|request| request.state)
            .or(self.delivery.map(|delivery| delivery.state))
    }

    fn pipeline(self) -> Option<PipelineState> {
        self.delivery
            .map(|delivery| delivery.pipeline)
            .or(self.request.and_then(|request| request.pipeline))
    }

    /// What it waits for, in the colour of who must act.
    fn standing(self, palette: &Palette) -> (String, Hsla) {
        if let Some(state @ (MergeRequestState::Merged | MergeRequestState::Closed)) = self.state() {
            let color = match state {
                MergeRequestState::Merged => palette.success_text,
                _ => palette.subtle,
            };
            return (state_label(state), color);
        }
        let Some(delivery) = self.delivery else {
            return (tr!("Lecture en cours", "Being read"), palette.subtle);
        };
        if let Some(blocker) = &delivery.blocker {
            let mut letters = blocker.chars();
            let first = letters
                .next()
                .map(|first| first.to_uppercase().chain(letters).collect());
            return (first.unwrap_or_default(), palette.subtle);
        }
        if delivery.findings_state == FindingsState::Fixable {
            return (tr!("Des retours à lire", "Findings to read"), palette.waiting_text);
        }
        if is_approved(delivery) {
            return (tr!("Prête à merger", "Ready to merge"), palette.success_text);
        }
        (
            tr!("Attend votre relecture", "Waits for your review"),
            palette.waiting_text,
        )
    }
}

fn row(
    id: SharedString,
    url: &str,
    known: Known,
    is_last: bool,
    store: &Entity<Store>,
    palette: &Palette,
) -> Stateful<Div> {
    let title = known
        .delivery
        .map(|delivery| delivery.title.clone())
        .or_else(|| known.request.and_then(|request| request.title.clone()));
    let title = title.map_or_else(|| url.to_owned(), |title| subject(&title));
    let (standing, color) = known.standing(palette);
    let is_over = matches!(
        known.state(),
        Some(MergeRequestState::Merged | MergeRequestState::Closed)
    );
    let pipeline = known
        .pipeline()
        .filter(|pipeline| !is_over && *pipeline != PipelineState::None)
        // What holds the merge request back may be its pipeline: said once.
        .filter(|pipeline| pipeline_label(*pipeline) != standing);
    let risk = known.delivery.filter(|_| !is_over).and_then(|delivery| delivery.risk);
    let piece = || div().flex().flex_none().items_center().gap(px(6.0));
    let details = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x_3()
        .gap_y_1()
        .text_size(text::LABEL)
        .line_height(px(18.0))
        .text_color(palette.muted_foreground)
        .child(div().font_weight(FontWeight::MEDIUM).text_color(color).child(standing))
        .children(known.request.map(|request| div().child(reference(request))))
        .children(pipeline.map(|pipeline| {
            piece()
                .child(pipeline_dot(pipeline, 7.0, palette))
                .child(pipeline_label(pipeline))
        }))
        .children(risk.map(|risk| {
            piece()
                .child(risk_bars(Some(risk), palette))
                .child(risk_label(Some(risk)))
        }));
    let (store, opened, hover) = (store.clone(), url.to_owned(), palette.bubble);
    let (icon, tint) = if known.state() == Some(MergeRequestState::Merged) {
        (IconName::Check, palette.success_text)
    } else {
        (IconName::Merge, palette.subtle)
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .py_3()
        .cursor_pointer()
        .keyboard_stop(palette)
        .aria_label(title.clone())
        .hover(move |style| style.bg(hover))
        // The outline clips to a rectangle: the ends follow its corners themselves.
        .when(is_last, |row| row.rounded_b(crate::thread_card::FRAME_INNER_RADIUS))
        .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_link(&opened, cx)))
        .child(disc(icon, 32.0, palette.bubble, tint))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(details),
        )
        .child(Icon::new(IconName::CaretRight).color(palette.muted_foreground))
}

/// The merge requests `urls`, one under the other. `id` names what they are drawn for.
pub fn merge_request_card(
    id: &str,
    urls: &[String],
    agent_id: Option<&str>,
    store: &Entity<Store>,
    palette: &Palette,
    cx: &App,
) -> AnyElement {
    let factory = &store.read(cx).factory;
    let rows = urls.iter().enumerate().map(|(index, url)| {
        let row = row(
            SharedString::from(format!("merge-request:{id}:{index}")),
            url,
            Known::of(url, agent_id, factory),
            index + 1 == urls.len(),
            store,
            palette,
        );
        row.when(index == 0, |row| row.rounded_t(crate::thread_card::FRAME_INNER_RADIUS))
            .when(index > 0, |row| row.border_t_1().border_color(palette.line))
    });
    frame(palette).children(rows).into_any_element()
}
