// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a delivery is named and coloured: its risk, its kind, its title and its approval.

use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::{Div, Hsla, ParentElement, Styled, div, px};

use crate::model::{AssignedView, DeliveryApproval, DeliveryKind, DeliveryView, RiskLevel};
use crate::theme::Palette;

/// The groups of the list; none for what Atlas has not read yet.
pub(super) const LEVELS: [Option<RiskLevel>; 5] = [
    Some(RiskLevel::VeryLow),
    Some(RiskLevel::Low),
    Some(RiskLevel::Medium),
    Some(RiskLevel::High),
    None,
];

pub(super) fn risk_label(risk: Option<RiskLevel>) -> String {
    match risk {
        Some(RiskLevel::VeryLow) => tr!("Risque très faible", "Very low risk"),
        Some(RiskLevel::Low) => tr!("Risque faible", "Low risk"),
        Some(RiskLevel::Medium) => tr!("Risque moyen", "Medium risk"),
        Some(RiskLevel::High) => tr!("Risque élevé", "High risk"),
        None => tr!("En cours de lecture", "Being read"),
    }
}

pub(super) fn risk_color(risk: Option<RiskLevel>, palette: &Palette) -> Hsla {
    match risk {
        Some(RiskLevel::VeryLow | RiskLevel::Low) => palette.success_text,
        Some(RiskLevel::Medium) => palette.waiting_text,
        Some(RiskLevel::High) => palette.blocked_text,
        None => palette.subtle,
    }
}

pub(super) fn kind_label(kind: DeliveryKind) -> (IconName, String) {
    match kind {
        DeliveryKind::Feature => (IconName::Plus, tr!("Fonctionnalité", "Feature")),
        DeliveryKind::Fix => (IconName::Bug, tr!("Fix", "Fix")),
        DeliveryKind::Docs => (IconName::File, tr!("Documentation", "Documentation")),
        DeliveryKind::Tests => (IconName::Check, tr!("Tests", "Tests")),
        DeliveryKind::Config => (IconName::Sliders, tr!("Configuration", "Configuration")),
        DeliveryKind::Other => (IconName::Code, tr!("Code", "Code")),
    }
}

/// The title of a merge request without what its forge asks for: `feat(shop): export, SHOP-12`.
pub(super) fn subject(title: &str) -> String {
    let words = match title.split_once(": ") {
        Some((prefix, rest)) if !prefix.contains(' ') => rest,
        _ => title,
    };
    let mut letters = words.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

pub(super) fn by_author(assigned: &AssignedView) -> String {
    tr!("de {}", "by {}", assigned.author)
}

pub(super) fn is_approved(delivery: &DeliveryView) -> bool {
    matches!(
        delivery.approval,
        Some(DeliveryApproval::Master | DeliveryApproval::Atlas)
    )
}

/// Bars as those of a signal, more of them lit as the risk grows.
pub(super) fn risk_bars(risk: Option<RiskLevel>, palette: &Palette) -> Div {
    let lit = risk.map_or(0, |risk| risk as usize + 1);
    let color = risk_color(risk, palette);
    let bars = (0..4_u8).map(|index| {
        div()
            .w(px(2.5))
            .h(px(4.0 + 3.0 * f32::from(index)))
            .rounded(px(1.0))
            .bg(if usize::from(index) < lit {
                color
            } else {
                palette.selected
            })
    });
    div().flex().flex_none().items_end().gap(px(1.5)).children(bars)
}
