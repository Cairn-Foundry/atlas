// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How a delivery is named and coloured: its risk, its kind, its title and its approval.

use adret::icon::IconName;
use atlas_i18n::tr;
use gpui_kit::{Div, Hsla};

use crate::model::{AssignedView, DeliveryApproval, DeliveryKind, DeliveryView, PipelineState, RiskLevel, Verdict};
use crate::theme::Palette;
use crate::ui::signal_bars;

/// The groups of the list; none for what Atlas has not read yet.
pub const LEVELS: [Option<RiskLevel>; 5] = [
    Some(RiskLevel::VeryLow),
    Some(RiskLevel::Low),
    Some(RiskLevel::Medium),
    Some(RiskLevel::High),
    None,
];

pub fn risk_label(risk: Option<RiskLevel>) -> String {
    match risk {
        Some(RiskLevel::VeryLow) => tr!("Risque très faible", "Very low risk"),
        Some(RiskLevel::Low) => tr!("Risque faible", "Low risk"),
        Some(RiskLevel::Medium) => tr!("Risque moyen", "Medium risk"),
        Some(RiskLevel::High) => tr!("Risque élevé", "High risk"),
        None => tr!("En cours de lecture", "Being read"),
    }
}

pub fn risk_color(risk: Option<RiskLevel>, palette: &Palette) -> Hsla {
    match risk {
        Some(RiskLevel::VeryLow | RiskLevel::Low) => palette.success_text,
        Some(RiskLevel::Medium) => palette.waiting_text,
        Some(RiskLevel::High) => palette.blocked_text,
        None => palette.subtle,
    }
}

pub fn kind_label(kind: DeliveryKind) -> (IconName, String) {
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
pub fn subject(title: &str) -> String {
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

pub fn by_author(assigned: &AssignedView) -> String {
    tr!("de {}", "by {}", assigned.author)
}

pub fn is_approved(delivery: &DeliveryView) -> bool {
    matches!(
        delivery.approval,
        Some(DeliveryApproval::User | DeliveryApproval::Atlas)
    )
}

/// Whether nothing holds the merge back. One the user approved only waits for its author, who may
/// also leave the merge to him.
pub fn is_mergeable(delivery: &DeliveryView) -> bool {
    let is_held = matches!(delivery.pipeline, PipelineState::Running | PipelineState::Failed);
    let is_only_answered = delivery.assigned.is_some() && is_approved(delivery);
    delivery.blocker.is_none() || (is_only_answered && !is_held && !delivery.has_conflicts)
}

/// What the user answered to the author, on the last commit.
pub fn verdict_label(verdict: Verdict) -> String {
    match verdict {
        Verdict::Comment => tr!("Commentée", "Commented"),
        Verdict::RequestChanges => tr!("Changements demandés", "Changes requested"),
    }
}

/// Everyone who approved on the forge, none when nobody did. The user goes last, and only when
/// nothing else says it: Atlas already tells what they approved.
pub fn approvers_label(delivery: &DeliveryView) -> Option<String> {
    let is_told = delivery.approval == Some(DeliveryApproval::User);
    let (own, others): (Vec<_>, Vec<_>) = delivery.approvers.iter().partition(|approver| approver.is_viewer);
    let own = own.into_iter().filter(|_| !is_told);
    let names = others.into_iter().chain(own).map(|approver| {
        let name = if approver.is_viewer {
            tr!("vous", "you")
        } else {
            approver.login.clone()
        };
        if approver.is_on_head {
            name
        } else {
            tr!("{name} (avant le dernier push)", "{name} (before the last push)")
        }
    });
    let names = names.collect::<Vec<_>>().join(", ");
    (!names.is_empty()).then(|| tr!("Approuvée par {names}", "Approved by {names}"))
}

/// Bars as those of a signal, more of them lit as the risk grows.
pub fn risk_bars(risk: Option<RiskLevel>, palette: &Palette) -> Div {
    let lit = risk.map_or(0, |risk| risk as usize + 1);
    signal_bars(lit, 4, 1.0, risk_color(risk, palette), palette)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn names_everyone_who_approved_and_never_the_user_twice() {
        let mut delivery: DeliveryView =
            serde_json::from_value(json!({ "agentId": "a", "url": "https://example.com/1",
            "headSha": "abc", "title": "feat: export", "project": "shop", "channelId": null, "state": "open",
            "pipeline": "success", "kind": "feature", "risk": null, "reasons": [], "added": 1, "removed": 0,
            "blocker": null, "isEnvironmentOpen": false, "targetBranch": "main", "hasConflicts": false,
            "hasFeedback": false, "isApprovedOnForge": true, "approval": null, "assigned": null,
            "findingsState": "current", "mergeOptions": { "deletesBranch": true, "squashes": false },
            "approvers": [{ "login": "jane", "isViewer": true, "isOnHead": true },
                { "login": "robin", "isViewer": false, "isOnHead": false }] }))
            .expect("a delivery");
        let others = "Approuvée par robin (avant le dernier push)";
        assert_eq!(approvers_label(&delivery), Some(format!("{others}, vous")));
        delivery.approval = Some(DeliveryApproval::User);
        assert_eq!(approvers_label(&delivery).as_deref(), Some(others));
        delivery.approvers.clear();
        assert_eq!(approvers_label(&delivery), None);
    }
}
