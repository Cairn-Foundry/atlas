// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What an audit or an analysis found, as a board read at a glance: where it stands, its figures, a
//! card per subject, then what is left to decide.

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, Div, FontWeight, Hsla, IntoElement, ParentElement, Styled, div, prelude::FluentBuilder, px,
};

use super::{CardUse, Drawing};
use crate::model::{CardAnswerInput, CardState, ReportBoard, ReportFigure, ReportLevel, ReportTopic};
use crate::theme::{Palette, text};
use crate::ui::{Pill, dot};

/// Narrower, two subjects go one under the other.
const TOPIC_WIDTH: f32 = 230.0;
const FIGURE_WIDTH: f32 = 110.0;

fn tone(level: ReportLevel, palette: &Palette) -> Hsla {
    match level {
        ReportLevel::Good => palette.success_text,
        ReportLevel::Watch => palette.waiting_text,
        ReportLevel::Problem => palette.blocked_text,
        ReportLevel::Neutral => palette.subtle,
    }
}

/// The word of the whole report, none when it judges nothing.
fn verdict(level: ReportLevel) -> Option<String> {
    match level {
        ReportLevel::Good => Some(tr!("Bon état", "In good shape")),
        ReportLevel::Watch => Some(tr!("À surveiller", "To watch")),
        ReportLevel::Problem => Some(tr!("À corriger", "To fix")),
        ReportLevel::Neutral => None,
    }
}

fn figure(figure: &ReportFigure, palette: &Palette) -> Div {
    let color = match figure.level {
        ReportLevel::Neutral => palette.foreground,
        level => tone(level, palette),
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(FIGURE_WIDTH))
        .gap(px(2.0))
        .rounded(px(14.0))
        .bg(palette.bubble)
        .px_4()
        .py_3()
        .child(
            div()
                .text_size(px(22.0))
                .line_height(px(28.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(figure.value.clone()),
        )
        .child(
            div()
                .text_size(text::SMALL)
                .line_height(px(16.0))
                .text_color(palette.subtle)
                .child(figure.label.clone()),
        )
}

impl Drawing<'_> {
    fn topic(&self, index: usize, topic: &ReportTopic) -> Div {
        let palette = self.palette;
        let mark = dot(8.0, tone(topic.level, palette));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(TOPIC_WIDTH))
            .gap(px(6.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(palette.line)
            .px_4()
            .py_3()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex().flex_none().h(px(20.0)).items_center().child(mark))
                    .child(
                        div()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(topic.title.clone()),
                    ),
            )
            .child(
                self.text(&format!("topic:{index}"), &topic.text)
                    .text_size(text::LABEL)
                    .line_height(px(18.0)),
            )
            .children(topic.action.as_ref().map(|action| {
                div()
                    .flex()
                    .gap_2()
                    .text_size(text::LABEL)
                    .line_height(px(18.0))
                    .child(
                        div().flex().flex_none().h(px(18.0)).items_center().child(
                            Icon::new(IconName::ArrowRight)
                                .size(px(13.0))
                                .color(palette.accent_text),
                        ),
                    )
                    .child(div().min_w_0().font_weight(FontWeight::MEDIUM).child(action.clone()))
            }))
    }

    pub(super) fn report(
        &self,
        board: &ReportBoard,
        picked: usize,
        held: &CardUse,
        failure: Option<String>,
    ) -> AnyElement {
        let (palette, content) = (self.palette, &self.card.content);
        let is_open = self.card.state == CardState::Open;
        let verdict = verdict(board.level).map(|word| {
            let color = tone(board.level, palette);
            div()
                .flex_none()
                .rounded(px(11.0))
                .bg(color.opacity(0.12))
                .px(px(10.0))
                .py(px(3.0))
                .text_size(text::SMALL)
                .line_height(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(word)
        });
        let title = div()
            .flex_1()
            .min_w_0()
            .text_size(text::PROSE)
            .line_height(px(22.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(content.title.clone());
        let head = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(div().flex().items_start().gap_3().child(title).children(verdict))
            .children(content.body.as_ref().map(|body| self.text("body", body)));
        let topics = board.topics.iter().enumerate();
        let topics: Vec<_> = topics.map(|(index, topic)| self.topic(index, topic)).collect();
        let whole = board.text.as_ref().map(|report| {
            let closed = tr!("Lire le rapport complet", "Read the whole report");
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_3()
                .when(held.is_unfolded, |part| {
                    part.child(self.text("report", report).w_full().text_color(palette.foreground))
                })
                .children(self.unfold(held.is_unfolded, closed))
        });
        let has_options = is_open && !content.options.is_empty();
        let choose = content.options.get(picked).filter(|_| is_open).map(|option| {
            let answer = CardAnswerInput::Reply {
                text: option.label.clone(),
            };
            self.answer(tr!("Choisir cette option", "Choose this option"), Pill::Accent, answer)
        });
        let seen = is_open.then(|| {
            let label = tr!("Rien à faire de plus", "Nothing more to do");
            self.answer(label, Pill::Quiet, CardAnswerInput::Approve)
        });
        let actions: Vec<_> = choose.into_iter().chain(seen).collect();
        let advice = content.advice.as_ref().filter(|_| is_open).map(|advice| {
            div()
                .text_color(palette.subtle)
                .child(tr!("Mon conseil : {advice}", "My advice: {advice}"))
        });
        self.frame()
            .gap_3()
            .px_5()
            .py_4()
            .child(head)
            .when(!board.figures.is_empty(), |card| {
                let figures = board.figures.iter().map(|found| figure(found, palette));
                card.child(div().flex().flex_wrap().gap_2().children(figures))
            })
            .when(!topics.is_empty(), |card| {
                card.child(div().flex().flex_wrap().gap_2().children(topics))
            })
            .children(whole)
            .when(has_options, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .mx(px(-12.0))
                        .children(self.options(content, picked)),
                )
            })
            .children(advice)
            .children(failure.map(|failure| div().text_color(palette.blocked_text).child(failure)))
            .when(!actions.is_empty(), |card| {
                card.child(div().flex().flex_wrap().gap_2().children(actions))
            })
            // Read without a word, there is nothing to say of it.
            .when(!is_open && self.card.answer.is_some(), |card| {
                card.child(self.settled())
            })
            .into_any_element()
    }
}
