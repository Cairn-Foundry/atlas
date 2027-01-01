// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the review says at a glance: the risk, a card per finding, and the rest folded away.

use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative,
};

use super::labels::{risk_color, risk_label};
use super::{DeliveriesView, call_key, heading};
use crate::markdown::markdown;
use crate::model::{AgentStatus, DeliveryDetail, DeliveryView, FindingSeverity, FindingView, FindingsState, RiskLevel};
use crate::theme::{MONO_FONT, Palette, SANS_FONT, text};
use crate::ui::{KeyboardStop as _, Pill, call_pill, disc, quiet_button, skeleton, tag, tip};

pub(super) const CARD_RADIUS: f32 = 18.0;
/// The buttons on the first line of a finding or of a comment.
pub(super) const ACT_SIDE: f32 = 28.0;
const SEVERITIES: [FindingSeverity; 5] = [
    FindingSeverity::Critical,
    FindingSeverity::High,
    FindingSeverity::Medium,
    FindingSeverity::Low,
    FindingSeverity::Nitpick,
];

fn severity_label(severity: FindingSeverity) -> String {
    match severity {
        FindingSeverity::Critical => tr!("Critique", "Critical"),
        FindingSeverity::High => tr!("Élevé", "High"),
        FindingSeverity::Medium => tr!("Moyen", "Medium"),
        FindingSeverity::Low => tr!("Faible", "Low"),
        FindingSeverity::Nitpick => tr!("Détail", "Nitpick"),
    }
}

/// The ink and the fill of a severity.
pub(super) fn severity_colors(severity: Option<FindingSeverity>, palette: &Palette) -> (Hsla, Hsla) {
    match severity {
        Some(FindingSeverity::Critical | FindingSeverity::High) => {
            (palette.blocked_text, palette.blocked.opacity(0.14))
        }
        Some(FindingSeverity::Medium) => (palette.waiting_text, palette.waiting_wash),
        Some(FindingSeverity::Low) => (palette.accent_text, palette.accent_wash),
        Some(FindingSeverity::Nitpick) | None => (palette.subtle, palette.bubble),
    }
}

pub(super) fn chip(text: String, (ink, fill): (Hsla, Hsla)) -> Div {
    div()
        .flex_none()
        .px(px(10.0))
        .py(px(3.0))
        .rounded(px(12.0))
        .bg(fill)
        .text_color(ink)
        .text_size(text::SMALL)
        .line_height(px(16.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// The risk of a merge, as four steps filled up to its level.
fn gauge(risk: RiskLevel, palette: &Palette) -> Div {
    let lit = risk as usize + 1;
    let color = risk_color(Some(risk), palette);
    let steps = (0..4).map(|index| {
        div()
            .flex_1()
            .h(px(6.0))
            .rounded(px(3.0))
            .bg(if index < lit { color } else { palette.selected })
    });
    div().flex().gap_1().children(steps)
}

/// The risk of a delivery and why, in one card.
pub(super) fn risk_card(delivery: &DeliveryView, detail: Option<&DeliveryDetail>, palette: &Palette) -> Option<Div> {
    let risk = delivery.risk?;
    let color = risk_color(Some(risk), palette);
    let icon = match risk {
        RiskLevel::VeryLow | RiskLevel::Low => IconName::Success,
        RiskLevel::Medium => IconName::Warning,
        RiskLevel::High => IconName::Danger,
    };
    let note = detail.and_then(|detail| detail.risk_note.clone()).unwrap_or_else(|| {
        if delivery.reasons.is_empty() {
            tr!(
                "Peu de lignes changent, et aucune dans une partie sensible.",
                "Few lines change, and none in a sensitive part."
            )
        } else {
            tr!("À cause de ce que la MR touche.", "Because of what the MR touches.")
        }
    });
    let reasons = delivery
        .reasons
        .iter()
        .map(|reason| chip(reason.clone(), (palette.foreground, palette.bubble)));
    Some(
        div()
            .flex()
            .gap_4()
            .p_5()
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(palette.line)
            .child(disc(icon, 44.0, color.opacity(0.14), color))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(
                        div()
                            .text_size(text::HEADING)
                            .line_height(px(22.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(color)
                            .child(risk_label(Some(risk))),
                    )
                    .child(gauge(risk, palette))
                    .child(div().text_size(text::BODY).line_height(px(21.0)).child(note))
                    .when(!delivery.reasons.is_empty(), |column| {
                        column.child(div().flex().flex_wrap().gap_2().children(reasons))
                    }),
            ),
    )
}

/// Whether a finding names this file. A reviewer may name it by the end of its path.
pub(super) fn is_about(finding: &FindingView, file: &str) -> bool {
    finding
        .path
        .as_ref()
        .is_some_and(|path| file == path || file.ends_with(&format!("/{path}")))
}

/// The finding as the user quotes it to talk about it.
fn quote(finding: &FindingView, url: &str) -> String {
    let place = finding.path.as_ref().map(|path| match finding.line {
        Some(line) => format!(" (`{path}:{line}`)"),
        None => format!(" (`{path}`)"),
    });
    let (title, place) = (&finding.title, place.unwrap_or_default());
    let about = tr!("À propos de cette remarque sur {url} :", "About this finding on {url}:");
    format!("{about}\n> {title}{place}\n\n")
}

impl DeliveriesView {
    /// The button that takes a finding to the discussion of its merge request.
    fn discuss(
        &self,
        id: String,
        finding: &FindingView,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let delivery = self.shown(cx)?;
        let words = quote(finding, &delivery.url);
        let label = tr!("Discuter de ce retour", "Discuss this finding");
        Some(
            quiet_button(
                SharedString::from(id),
                Icon::new(IconName::Chat),
                label,
                ACT_SIDE,
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |store, cx| {
                    store.open_discussion(&delivery, Some(words.clone()), cx);
                });
            })),
        )
    }

    /// A finding among the lines it is about.
    pub(super) fn finding_note(
        &self,
        index: usize,
        finding: &FindingView,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let (ink, fill) = severity_colors(finding.severity, palette);
        let agents = &self.store.read(cx).factory.agents;
        let words = |part: &str, text: &str| markdown(format!("{part}:{index}"), text, agents, &[], &self.store);
        div()
            .flex()
            .flex_col()
            .gap_1()
            .mx_4()
            .my_2()
            .px_4()
            .py_3()
            .rounded(px(14.0))
            .bg(palette.background)
            .border_1()
            .border_color(ink.opacity(0.35))
            .font_family(SANS_FONT)
            .text_size(text::BODY)
            .line_height(px(21.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(
                        finding
                            .severity
                            .map(|severity| chip(severity_label(severity), (ink, fill))),
                    )
                    .children(finding.category.clone().map(|category| tag(category, palette)))
                    .child(div().flex_1())
                    .children(self.discuss(format!("discuss-note:{index}"), finding, palette, cx)),
            )
            .child(words("diff-title", &finding.title).font_weight(FontWeight::SEMIBOLD))
            .when(!finding.text.is_empty(), |note| {
                note.child(words("diff-text", &finding.text).text_color(palette.subtle))
            })
    }

    fn finding(
        &self,
        index: usize,
        finding: &FindingView,
        detail: &DeliveryDetail,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let colors = severity_colors(finding.severity, palette);
        let place = finding.path.as_ref().map(|path| {
            let place = match finding.line {
                Some(line) => format!("{path}:{line}"),
                None => path.clone(),
            };
            let changed = detail.files.iter().find(|file| is_about(finding, &file.path));
            let link = div()
                .id(SharedString::from(format!("finding:{index}")))
                .min_w_0()
                .truncate()
                .rounded(px(6.0))
                .font_family(MONO_FONT)
                .text_size(text::SMALL)
                .text_color(palette.subtle)
                .child(place);
            match changed.map(|file| file.path.clone()) {
                Some(path) => link
                    .text_color(palette.accent_text)
                    .cursor_pointer()
                    .keyboard_stop(palette)
                    .tooltip(tip(tr!("Voir dans les changements", "Show in the changes")))
                    .hover(gpui_kit::Styled::underline)
                    .on_click(cx.listener(move |this, _, window, cx| this.go_to_file(&path, window, cx))),
                None => link,
            }
        });
        let store = self.store.read(cx);
        let text = (!finding.text.is_empty()).then(|| {
            let id = format!("finding-text:{index}");
            markdown(id, &finding.text, &store.factory.agents, &[], &self.store)
                .text_size(text::BODY)
                .line_height(px(21.0))
                .text_color(palette.subtle)
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded(px(CARD_RADIUS))
            .border_1()
            .border_color(palette.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(finding.severity.map(|severity| chip(severity_label(severity), colors)))
                    .children(finding.category.clone().map(|category| tag(category, palette)))
                    .child(div().flex_1())
                    .children(place)
                    .children(self.discuss(format!("discuss:{index}"), finding, palette, cx)),
            )
            .child(
                markdown(
                    format!("finding-title:{index}"),
                    &finding.title,
                    &store.factory.agents,
                    &[],
                    &self.store,
                )
                .text_size(text::PROSE)
                .line_height(px(22.0))
                .font_weight(FontWeight::SEMIBOLD),
            )
            .children(text)
    }

    /// The place of the findings while the agent reviews.
    fn review_under_way(palette: &Palette) -> Div {
        let lines = [0.3, 0.75, 0.55].map(|width| skeleton(relative(width), 12.0, palette));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(text::BODY)
                    .text_color(palette.muted_foreground)
                    .child(tr!(
                        "L'agent relit la MR, ses retours s'afficheront ici.",
                        "The agent is reviewing the MR, its findings will show here."
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded(px(CARD_RADIUS))
                    .border_1()
                    .border_color(palette.line)
                    .children(lines),
            )
    }

    /// Why no findings are shown: they are still to come, or of another commit.
    fn stale_findings(&self, delivery: &DeliveryView, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let store = self.store.read(cx);
        let (why, again) = match delivery.findings_state {
            FindingsState::Current | FindingsState::Fixable => return None,
            FindingsState::Renewing => {
                let agent = store.factory.agent(&delivery.agent_id);
                if agent.is_none_or(|agent| agent.status == AgentStatus::Working) {
                    return Some(Self::review_under_way(palette));
                }
                (
                    tr!(
                        "La review n'est pas finie : l'agent est en pause.",
                        "The review is not over: the agent is paused."
                    ),
                    None,
                )
            }
            FindingsState::Outdated => {
                let picked = delivery.clone();
                let again = call_pill(
                    &call_key(delivery),
                    tr!("Relire maintenant", "Review now"),
                    Pill::Quiet,
                    store,
                    palette,
                    cx.listener(move |this, _, _, cx| this.review_again(&picked, cx)),
                );
                (
                    tr!(
                        "Le code a changé depuis la dernière review. Il sera relu dès que la pipeline sera passée.",
                        "The code changed since the last review. It will be reviewed once the pipeline has passed."
                    ),
                    Some(again),
                )
            }
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .text_size(text::BODY)
                .text_color(palette.muted_foreground)
                .child(div().flex_1().min_w_0().child(why))
                .children(again),
        )
    }

    /// A card per finding, the counts of each severity above them.
    pub(super) fn findings(
        &self,
        delivery: &DeliveryView,
        detail: &DeliveryDetail,
        palette: &Palette,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let column = div().flex().flex_col().gap_3();
        let title = heading(tr!("Review de l'agent", "Review of the agent"));
        if let Some(stale) = self.stale_findings(delivery, palette, cx) {
            return Some(column.child(title).child(stale));
        }
        let findings = detail.findings.as_ref()?;
        if findings.is_empty() {
            return Some(
                column.child(title).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .p_4()
                        .rounded(px(CARD_RADIUS))
                        .bg(palette.success.opacity(0.12))
                        .text_size(text::BODY)
                        .child(Icon::new(IconName::Success).color(palette.success_text))
                        .child(tr!(
                            "Aucun problème trouvé sur l'ensemble de la MR.",
                            "No problem found in the whole MR."
                        )),
                ),
            );
        }
        let counts = SEVERITIES.into_iter().filter_map(|severity| {
            let count = findings
                .iter()
                .filter(|finding| finding.severity == Some(severity))
                .count();
            let label = format!("{count} {}", severity_label(severity).to_lowercase());
            (count > 0).then(|| chip(label, severity_colors(Some(severity), palette)))
        });
        let cards = findings
            .iter()
            .enumerate()
            .map(|(index, finding)| self.finding(index, finding, detail, palette, cx));
        let fix = (delivery.findings_state == FindingsState::Fixable).then(|| {
            let picked = delivery.clone();
            call_pill(
                &call_key(delivery),
                tr!("Corriger ces retours", "Fix these findings"),
                Pill::Quiet,
                self.store.read(cx),
                palette,
                cx.listener(move |this, _, _, cx| this.fix_findings(&picked, cx)),
            )
        });
        Some(
            column
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(title)
                        .children(counts)
                        .child(div().flex_1())
                        .children(fix)
                        .children(self.publish_button(delivery, palette, cx)),
                )
                .children(cards),
        )
    }

    fn section_text(&self, id: &str, text: &str, palette: &Palette, cx: &Context<Self>) -> Div {
        let agents = &self.store.read(cx).factory.agents;
        markdown(format!("delivery-section:{id}"), text, agents, &[], &self.store)
            .text_size(text::BODY)
            .line_height(px(22.0))
            .text_color(palette.subtle)
    }

    /// What to read first, in full.
    pub(super) fn main_sections(&self, detail: &DeliveryDetail, palette: &Palette, cx: &Context<Self>) -> Vec<Div> {
        let main = detail.sections.iter().filter(|section| section.is_main);
        main.map(|section| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(heading(section.title.clone()))
                .child(self.section_text(&section.title, &section.text, palette, cx))
        })
        .collect()
    }

    /// The rest of the report, one row to open for each part.
    pub(super) fn details(&self, detail: &DeliveryDetail, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let parts: Vec<_> = detail.sections.iter().filter(|section| !section.is_main).collect();
        if parts.is_empty() {
            return None;
        }
        let last = parts.len() - 1;
        let rows = parts.into_iter().enumerate().map(|(index, section)| {
            let is_open = self.open_sections.contains(&section.title);
            let (title, hover) = (section.title.clone(), palette.bubble);
            let radius = px(CARD_RADIUS - 1.0);
            let head = div()
                .id(SharedString::from(format!("section:{title}")))
                .flex()
                .items_center()
                .gap_3()
                .h(px(44.0))
                .px_4()
                .when(index == 0, |row| row.rounded_t(radius))
                .when(index == last && !is_open, |row| row.rounded_b(radius))
                .cursor_pointer()
                .keyboard_stop(palette)
                .aria_label(title.clone())
                .aria_expanded(is_open)
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open_sections.remove(&title) {
                        this.open_sections.insert(title.clone());
                    }
                    cx.notify();
                }))
                .child(
                    Icon::new(if is_open {
                        IconName::CaretDown
                    } else {
                        IconName::CaretRight
                    })
                    .color(palette.subtle),
                )
                .child(
                    div()
                        .text_size(text::BODY)
                        .font_weight(FontWeight::MEDIUM)
                        .child(section.title.clone()),
                );
            let text = is_open.then(|| {
                div()
                    .px_4()
                    .pb_4()
                    .child(self.section_text(&section.title, &section.text, palette, cx))
            });
            div()
                .when(index > 0, |row| row.border_t_1().border_color(palette.line))
                .child(head)
                .children(text)
                .into_any_element()
        });
        let rows: Vec<AnyElement> = rows.collect();
        Some(
            div()
                .flex()
                .flex_col()
                .rounded(px(CARD_RADIUS))
                .border_1()
                .border_color(palette.line)
                .children(rows),
        )
    }
}
