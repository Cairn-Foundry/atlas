// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How Atlas speaks and what it does without asking: the cards the welcome and the settings share.

use std::ops::RangeInclusive;

use adret::components::choice::{SegmentedControl, Switch};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, Div, Entity, FontWeight, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, prelude::FluentBuilder, px,
};

use crate::model::ApprovalRecord;
use crate::store::Store;
use crate::theme::Palette;
use crate::thread_card::{frame, option_row};
use crate::ui::round_button;

const SESSIONS: &str = "autonomy.sessions";
const SESSION_BOUNDS: RangeInclusive<u32> = 1..=10;
const QUOTA_BOUNDS: RangeInclusive<u32> = 10..=100;
const QUOTA_STEP: u32 = 5;
const STYLES: [&str; 3] = ["direct", "detailed", "warm"];
const ADDRESSES: [&str; 2] = ["formal", "informal"];
/// What the master may let Atlas do without asking, the most used first.
const PERMISSIONS: [&str; 5] = [
    "allow.merge",
    "allow.write",
    "allow.install",
    "allow.delete",
    "allow.launch",
];

pub fn card_title(text: String) -> Div {
    div()
        .px_5()
        .pt(px(14.0))
        .pb_3()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// A line of a card: what it is about on the left, its control on the right.
pub fn card_row(title: String, detail: Option<String>, control: Option<AnyElement>, palette: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .px_5()
        .py_3()
        .border_t_1()
        .border_color(palette.line)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .children(detail.map(|detail| {
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(palette.subtle)
                        .child(detail)
                })),
        )
        .children(control)
}

fn value(store: &Entity<Store>, key: &str, cx: &App) -> String {
    store.read(cx).factory.setting(key).unwrap_or_default().to_owned()
}

fn switch(store: &Entity<Store>, key: &'static str, label: &str, values: [&'static str; 2], cx: &App) -> AnyElement {
    let [off, on] = values;
    let is_on = value(store, key, cx) == on;
    let store = store.clone();
    Switch::new(key, label.to_owned(), is_on)
        .without_label()
        .on_change(move |is_on, _, cx| {
            store.update(cx, |store, cx| store.set_setting(key, if is_on { on } else { off }, cx));
        })
        .into_any_element()
}

/// What Atlas does on its own, each with its switch.
pub fn freedoms_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    let rows = [
        (
            "autonomy.explore",
            tr!("Explorer et proposer des tâches", "Explore and suggest tasks"),
            tr!(
                "Bugs, refactors et optimisations trouvés en route",
                "Bugs, refactors and optimisations found on the way"
            ),
        ),
        (
            "autonomy.fixes",
            tr!("Lancer les petits fixes", "Launch small fixes"),
            tr!(
                "Une branche, une MR en brouillon et un court résumé",
                "A branch, a draft MR and a short summary"
            ),
        ),
        (
            "autonomy.advised",
            tr!("Suivre l'option conseillée", "Follow the advised option"),
            tr!(
                "Pour les choix de routine, une fois le plan validé",
                "For routine choices, once the plan is approved"
            ),
        ),
        (
            "autonomy.resume",
            tr!("Reprendre quand le quota revient", "Resume when the quota is back"),
            tr!(
                "Le travail repart là où il s'était arrêté",
                "The work starts again where it stopped"
            ),
        ),
        (
            "autonomy.approve",
            tr!("Approuver les MR à faible risque", "Approve low-risk MRs"),
            approval_text(store.read(cx).factory.approval_record),
        ),
        (
            "sources.reviews",
            tr!(
                "Relire les MR qui vous sont attribuées",
                "Review the MRs assigned to you"
            ),
            tr!(
                "Le rapport va dans Livraison, rien n'est publié sur la forge",
                "The report goes to Deliveries, nothing is posted on the forge"
            ),
        ),
        (
            "sources.issues",
            tr!("Suivre les tickets assignés", "Follow the assigned issues"),
            tr!(
                "Ceux de GitHub, GitLab et Jira entrent dans vos tâches, à vous de les lancer",
                "Those of GitHub, GitLab and Jira enter your tasks, for you to start"
            ),
        ),
    ];
    frame(palette)
        .child(card_title(tr!("Sans vous demander", "Without asking you")))
        .children(rows.map(|(key, title, detail)| {
            let control = switch(store, key, &title, ["off", "on"], cx);
            card_row(title, Some(detail), Some(control), palette)
        }))
}

/// How far the master can trust the approvals of Atlas, from those it only noted.
fn approval_text(record: ApprovalRecord) -> String {
    let (agreed, count) = (record.agreed, record.agreed + record.disagreed);
    if count == 0 {
        tr!(
            "Éteint, Atlas note seulement ce qu'il aurait approuvé, pour comparer avec vous",
            "Off, Atlas only notes what it would have approved, to compare with you"
        )
    } else {
        tr!(
            "Vous avez décidé comme Atlas {agreed} fois sur {count}. L'approbation reste dans Atlas",
            "You decided as Atlas {agreed} times out of {count}. The approval stays in Atlas"
        )
    }
}

fn permission_label(key: &str) -> String {
    match key {
        "allow.merge" => tr!("Merger ou déployer", "Merge or deploy"),
        "allow.write" => tr!("Écrire en votre nom", "Write in your name"),
        "allow.install" => tr!("Changer votre système", "Change your system"),
        "allow.delete" => tr!("Supprimer pour de bon", "Delete for good"),
        _ => tr!("Lancer un gros chantier", "Launch a big piece of work"),
    }
}

/// What always waits for the master, as it is until he decides otherwise.
pub fn always_asked(palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .rounded(px(20.0))
        .bg(palette.bubble)
        .px_5()
        .py_4()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr!("Toujours avec votre accord", "Always with your approval")),
        )
        .child(div().flex().flex_wrap().gap_y_2().children(PERMISSIONS.map(|key| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .w(gpui_kit::relative(0.5))
                .child(Icon::new(IconName::Lock))
                .child(permission_label(key))
        })))
}

/// The same actions, with what the master decided for each of them.
pub fn permissions_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    frame(palette)
        .child(card_title(tr!(
            "Demander votre accord avant de",
            "Ask for your approval before"
        )))
        .children(PERMISSIONS.map(|key| {
            let title = permission_label(key);
            // On is the safe side: the switch says that Atlas asks.
            let control = switch(store, key, &title, ["allow", "ask"], cx);
            card_row(title, None, Some(control), palette)
        }))
}

/// Changes a number of the settings by `step`, within `bounds`.
fn stepper(
    store: &Entity<Store>,
    key: &'static str,
    bounds: RangeInclusive<u32>,
    step: u32,
    unit: &str,
    palette: &Palette,
    cx: &App,
) -> AnyElement {
    let count: u32 = value(store, key, cx).parse().unwrap_or(*bounds.start());
    let button = |name: &str, icon, label: String, next: u32| {
        let store = store.clone();
        let is_kept = bounds.contains(&next);
        let id = SharedString::from(format!("{name}:{key}"));
        round_button(id, icon, label, 32.0, palette, move |_, _, cx| {
            if is_kept {
                store.update(cx, |store, cx| store.set_setting(key, next.to_string(), cx));
            }
        })
        .when(!is_kept, |button| button.opacity(0.4))
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(button(
            "less",
            IconName::Minus,
            tr!("Moins", "Less"),
            count.saturating_sub(step),
        ))
        .child(
            div()
                .min_w(px(24.0))
                .text_center()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{count}{unit}")),
        )
        .child(button("more", IconName::Plus, tr!("Plus", "More"), count + step))
        .into_any_element()
}

/// What of the quota Atlas may use by itself.
pub fn limits_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    let rows = [
        (
            "quota.fiveHour",
            tr!("Sur 5 heures", "Over 5 hours"),
            tr!(
                "Au-delà, seules vos demandes passent",
                "Past it, only what you ask goes through"
            ),
        ),
        (
            "quota.weekStart",
            tr!("Sur 7 jours, au début", "Over 7 days, at first"),
            tr!(
                "Pendant les 3 premiers jours de la semaine",
                "During the first 3 days of the week"
            ),
        ),
        (
            "quota.weekMax",
            tr!("Sur 7 jours, au maximum", "Over 7 days, at most"),
            tr!(
                "La limite monte de 10 points par jour jusque-là",
                "The limit rises by 10 points a day up to it"
            ),
        ),
    ];
    frame(palette)
        .child(card_title(tr!("Limites de l'autonomie", "Limits of the autonomy")))
        .children(rows.map(|(key, title, detail)| {
            let control = stepper(store, key, QUOTA_BOUNDS, QUOTA_STEP, " %", palette, cx);
            card_row(title, Some(detail), Some(control), palette)
        }))
}

pub fn sessions_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    let control = stepper(store, SESSIONS, SESSION_BOUNDS, 1, "", palette, cx);
    frame(palette)
        .child(card_title(tr!("Travail en parallèle", "Parallel work")))
        .child(card_row(
            tr!(
                "Sessions autonomes en même temps",
                "Autonomous sessions at the same time"
            ),
            Some(tr!(
                "Ce que vous demandez vous-même passe toujours",
                "What you ask yourself always goes through"
            )),
            Some(control),
            palette,
        ))
}

/// The tone in a few words, for the line that sums it up.
pub fn tone_summary(store: &Store) -> String {
    let setting = |key| store.factory.setting(key).unwrap_or_default();
    let style = match setting("tone.style") {
        "detailed" => tr!("Détaillé", "Detailed"),
        "warm" => tr!("Chaleureux", "Warm"),
        _ => "Direct".to_owned(),
    };
    if setting("tone.address") == "informal" {
        tr!("{style}, avec tu", "{style}, informal")
    } else {
        tr!("{style}, avec vous", "{style}, formal")
    }
}

/// A sentence as Atlas would say it with the tone that is picked.
fn tone_example(style: &str, address: &str) -> String {
    let is_informal = address == "informal";
    match (style, is_informal) {
        ("detailed", false) => tr!(
            "Le tri est corrigé : la date était comparée comme du texte. Les tests passent, la MR vous attend.",
            "The sorting is fixed: the date was compared as text. The tests pass, the MR waits for you."
        ),
        ("detailed", true) => tr!(
            "Le tri est corrigé : la date était comparée comme du texte. Les tests passent, la MR t'attend.",
            "The sorting is fixed: the date was compared as text. The tests pass, the MR waits for you."
        ),
        ("warm", false) => tr!(
            "C'est réparé, le tri marche à nouveau ! La MR vous attend quand vous voulez.",
            "All fixed, the sorting works again! The MR is there whenever you like."
        ),
        ("warm", true) => tr!(
            "C'est réparé, le tri marche à nouveau ! La MR t'attend quand tu veux.",
            "All fixed, the sorting works again! The MR is there whenever you like."
        ),
        (_, false) => tr!(
            "Le tri est corrigé. La MR vous attend.",
            "The sorting is fixed. The MR waits for you."
        ),
        (_, true) => tr!(
            "Le tri est corrigé. La MR t'attend.",
            "The sorting is fixed. The MR waits for you."
        ),
    }
}

pub fn tone_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    let (style, address) = (value(store, "tone.style", cx), value(store, "tone.address", cx));
    let styles = STYLES.map(|name| {
        let (label, detail) = match name {
            "direct" => (
                "Direct".to_owned(),
                tr!(
                    "L'essentiel, en une ou deux phrases",
                    "The essential, in a sentence or two"
                ),
            ),
            "detailed" => (
                tr!("Détaillé", "Detailed"),
                tr!(
                    "Avec les raisons et ce qui a été vérifié",
                    "With the reasons and what was checked"
                ),
            ),
            _ => (
                tr!("Chaleureux", "Warm"),
                tr!("Le même contenu, plus décontracté", "The same content, more relaxed"),
            ),
        };
        let store = store.clone();
        let id = SharedString::from(format!("tone:{name}"));
        option_row(id, &label, Some(&detail), false, style == name, palette).on_click(move |_, _, cx| {
            store.update(cx, |store, cx| store.set_setting("tone.style", name, cx));
        })
    });
    let picked = ADDRESSES.iter().position(|name| *name == address).unwrap_or_default();
    let handle = store.clone();
    let address_label = tr!("Vous ou tu", "Formal or informal");
    let addresses = SegmentedControl::new(
        "address",
        address_label.clone(),
        [tr!("Vous", "Formal"), tr!("Tu", "Informal")],
        picked,
    )
    .on_change(move |index, _, cx| {
        handle.update(cx, |store, cx| store.set_setting("tone.address", ADDRESSES[index], cx));
    });
    frame(palette)
        .child(div().flex().flex_col().gap(px(2.0)).p_2().children(styles))
        .child(card_row(
            address_label,
            None,
            Some(addresses.into_any_element()),
            palette,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .px_5()
                .py_4()
                .border_t_1()
                .border_color(palette.line)
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(palette.muted_foreground)
                        .child(tr!("Ce que ça donne", "What it looks like")),
                )
                .child(
                    div()
                        .rounded(px(20.0))
                        .rounded_bl(px(6.0))
                        .bg(palette.bubble)
                        .px_4()
                        .py_3()
                        .text_size(px(15.0))
                        .line_height(px(22.0))
                        .child(tone_example(&style, &address)),
                ),
        )
}

/// Why the last change of one of these settings was refused.
pub fn failure(store: &Store) -> Option<String> {
    let fallback = || tr!("Le réglage n'a pas été enregistré.", "The setting was not saved.");
    PERMISSIONS
        .into_iter()
        .chain([
            SESSIONS,
            "tone.style",
            "tone.address",
            "autonomy.explore",
            "autonomy.fixes",
            "autonomy.advised",
            "autonomy.resume",
            "autonomy.approve",
            "sources.reviews",
            "sources.issues",
        ])
        .find_map(|key| store.failure(&format!("setting:{key}"), fallback()))
}
