// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How Atlas speaks and what it does without asking: the cards the welcome and the settings share.

use std::ops::RangeInclusive;

use adret::components::choice::{SegmentedControl, Switch};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::settings::{
    self, ADDRESSES, AWAKE_MODES, CHANNEL_MODEL, FREEDOMS, KEEP_AWAKE, MAIN_MODEL, NEWS_MODEL, PERMISSIONS,
    QUOTA_BOUNDS, SESSION_BOUNDS, SESSIONS, STYLES, TO_REVIEW, TO_REVIEW_BOUNDS, label,
};
use gpui_kit::{
    AnyElement, App, Div, Entity, FontWeight, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, prelude::FluentBuilder, px,
};

use crate::model::ApprovalRecord;
use crate::store::Store;
use crate::theme::{Palette, text};
use crate::thread_card::{frame, option_row};
use crate::ui::{round_button, segments};

const QUOTA_STEP: u32 = 5;
/// The names Claude Code takes for the latest model of each family.
pub const MODELS: [&str; 3] = ["haiku", "sonnet", "opus"];
pub const MODEL_LABELS: [&str; 3] = ["Haiku", "Sonnet", "Opus"];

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
                        .text_size(text::LABEL)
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

pub fn switch(
    store: &Entity<Store>,
    key: &'static str,
    label: &str,
    values: [&'static str; 2],
    cx: &App,
) -> AnyElement {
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
    let detail = |key: &str| match key {
        settings::EXPLORE => tr!(
            "Bugs, refactors et optimisations trouvés en route",
            "Bugs, refactors and optimisations found on the way"
        ),
        settings::FIXES => tr!(
            "Une branche, une MR en brouillon et un court résumé",
            "A branch, a draft MR and a short summary"
        ),
        settings::POOL => tr!(
            "À tout moment, dans l'ordre de mon plan et tant que le quota le permet",
            "At any time, in the order of my plan and as long as the quota allows it"
        ),
        settings::ADVISED => tr!(
            "Pour les choix de routine, une fois le plan validé",
            "For routine choices, once the plan is approved"
        ),
        settings::RESUME => tr!(
            "Le travail repart là où il s'était arrêté",
            "The work starts again where it stopped"
        ),
        settings::APPROVE => approval_text(store.read(cx).factory.approval_record),
        settings::FEEDBACK => tr!(
            "Pipeline en échec ou commentaires : l'agent reprend sa MR, les vôtres deviennent des tâches",
            "Failed pipeline or comments: the agent goes back to its MR, yours become tasks"
        ),
        settings::REVIEWER => tr!(
            "Dès qu'une review vous est demandée, puis à chaque nouveau push",
            "As soon as your review is asked for, then at each new push"
        ),
        settings::REVIEWS => tr!(
            "Le rapport va dans Livraison, rien n'est publié sur la forge",
            "The report goes to Deliveries, nothing is posted on the forge"
        ),
        settings::TICKETS => tr!(
            "En cours, en revue, puis terminé une fois tout mergé, sur Jira, GitHub et GitLab",
            "In progress, in review, then done once all is merged, on Jira, GitHub and GitLab"
        ),
        _ => tr!(
            "Ceux de GitHub, GitLab et Jira entrent dans vos tâches, à vous de les lancer",
            "Those of GitHub, GitLab and Jira enter your tasks, for you to start"
        ),
    };
    frame(palette)
        .child(card_title(tr!("Sans vous demander", "Without asking you")))
        .children(FREEDOMS.map(|key| {
            let title = label(key);
            let control = switch(store, key, &title, [settings::OFF, settings::ON], cx);
            card_row(title, Some(detail(key)), Some(control), palette)
        }))
}

/// Never, when the master says so, or as long as something runs.
pub fn awake_choice(store: &Entity<Store>, cx: &App) -> AnyElement {
    let mode = value(store, KEEP_AWAKE, cx);
    let store = store.clone();
    segments(
        KEEP_AWAKE,
        label(KEEP_AWAKE),
        [tr!("Désactivé", "Off"), tr!("Manuel", "Manual"), tr!("Auto", "Auto")],
        AWAKE_MODES.iter().position(|name| *name == mode),
        move |picked, _, cx| store.update(cx, |store, cx| store.set_setting(KEEP_AWAKE, AWAKE_MODES[*picked], cx)),
    )
    .into_any_element()
}

/// What the choice made of keeping the machine awake does.
pub fn awake_text(store: &Store) -> String {
    match store.factory.setting(KEEP_AWAKE) {
        Some(settings::MANUAL) => tr!(
            "La tasse dans la barre de gauche l'active ou la coupe, quand vous voulez.",
            "The cup in the bar on the left turns it on or off, whenever you want."
        ),
        Some(settings::AUTO) => tr!(
            "Dès que quelque chose tourne, jusqu'à ce que tous les channels aient fini.",
            "As soon as something runs, until every channel is done."
        ),
        _ => tr!(
            "La machine se met en veille comme d'habitude, même si un agent travaille.",
            "The machine goes to sleep as usual, even while an agent works."
        ),
    }
}

/// None on Windows, which Atlas does not know how to keep awake.
pub fn awake_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Option<Div> {
    if cfg!(windows) {
        return None;
    }
    let row = card_row(
        label(KEEP_AWAKE),
        Some(awake_text(store.read(cx))),
        Some(awake_choice(store, cx)),
        palette,
    );
    Some(frame(palette).child(row.border_t_0()))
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
            "Vous avez décidé comme Atlas {agreed} fois sur {count}. Seules vos approbations vont sur la forge",
            "You decided as Atlas {agreed} times out of {count}. Only your approvals go to the forge"
        )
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
        .text_size(text::BODY)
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
                .child(label(key))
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
            let title = label(key);
            // On is the safe side: the switch says that Atlas asks.
            let control = switch(store, key, &title, [settings::ALLOW, settings::ASK], cx);
            card_row(title, None, Some(control), palette)
        }))
}

/// What a merge does besides, until the master picks otherwise on a merge request.
pub fn merge_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    let rows = [
        (
            settings::DELETE_BRANCH,
            tr!("Supprimer la branche", "Delete the branch"),
        ),
        (settings::SQUASH, tr!("Squasher les commits", "Squash the commits")),
    ];
    frame(palette)
        .child(card_title(tr!("Au merge d'une MR", "When a MR is merged")))
        .children(rows.map(|(key, title)| {
            let control = switch(store, key, &title, [settings::OFF, settings::ON], cx);
            card_row(title, None, Some(control), palette)
        }))
        .child(
            div()
                .px_5()
                .py_3()
                .border_t_1()
                .border_color(palette.line)
                .text_size(text::LABEL)
                .line_height(px(18.0))
                .text_color(palette.subtle)
                .child(tr!(
                    "Chaque MR garde ce que vous choisissez dans ses options.",
                    "Each MR keeps what you pick in its options."
                )),
        )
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
            settings::QUOTA_FIVE_HOUR,
            tr!("Sur 5 heures", "Over 5 hours"),
            tr!(
                "Au-delà, seules vos demandes passent",
                "Past it, only what you ask goes through"
            ),
        ),
        (
            settings::QUOTA_WEEK_START,
            tr!("Sur 7 jours, au début", "Over 7 days, at first"),
            tr!(
                "Pendant les 3 premiers jours de la semaine",
                "During the first 3 days of the week"
            ),
        ),
        (
            settings::QUOTA_WEEK_MAX,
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

/// Which model answers where; none is picked when the master named another one.
pub fn models_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    let rows = [
        (
            MAIN_MODEL,
            tr!(
                "Vos échanges dans le fil principal, et le tri des tickets",
                "What you say in the main thread, and the sorting of the tickets"
            ),
        ),
        (
            CHANNEL_MODEL,
            tr!(
                "Vos échanges dans les channels. Les agents gardent le modèle de leurs étapes",
                "What you say in the channels. The agents keep the model of their steps"
            ),
        ),
        (
            NEWS_MODEL,
            tr!(
                "Ce qu'Atlas raconte de lui-même dans le fil principal, et le nom des channels",
                "What Atlas tells by itself in the main thread, and the names of the channels"
            ),
        ),
    ];
    frame(palette)
        .child(card_title(tr!("Modèles", "Models")))
        .children(rows.map(|(key, detail)| {
            let model = value(store, key, cx);
            let store = store.clone();
            let control = segments(
                key,
                label(key),
                MODEL_LABELS.map(str::to_owned),
                MODELS.iter().position(|name| *name == model),
                move |picked, _, cx| store.update(cx, |store, cx| store.set_setting(key, MODELS[*picked], cx)),
            );
            card_row(label(key), Some(detail), Some(control.into_any_element()), palette)
        }))
}

pub fn sessions_card(store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    let control = stepper(store, SESSIONS, SESSION_BOUNDS, 1, "", palette, cx);
    let to_review = stepper(store, TO_REVIEW, TO_REVIEW_BOUNDS, 1, "", palette, cx);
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
        .child(card_row(
            tr!("MR en attente de votre relecture", "MRs waiting for your review"),
            Some(tr!(
                "Au-delà, je n'en ouvre plus de moi-même. Les rapports et les audits ne comptent pas",
                "Past that, I open no more by myself. Reports and audits do not count"
            )),
            Some(to_review),
            palette,
        ))
}

/// The tone in a few words, for the line that sums it up.
pub fn tone_summary(store: &Store) -> String {
    let setting = |key| store.factory.setting(key).unwrap_or_default();
    let style = match setting(settings::TONE_STYLE) {
        settings::DETAILED => tr!("Détaillé", "Detailed"),
        settings::WARM => tr!("Chaleureux", "Warm"),
        _ => "Direct".to_owned(),
    };
    if setting(settings::TONE_ADDRESS) == settings::INFORMAL {
        tr!("{style}, avec tu", "{style}, informal")
    } else {
        tr!("{style}, avec vous", "{style}, formal")
    }
}

/// A sentence as Atlas would say it with the tone that is picked.
fn tone_example(style: &str, address: &str) -> String {
    let is_informal = address == settings::INFORMAL;
    match (style, is_informal) {
        (settings::DETAILED, false) => tr!(
            "Le tri est corrigé : la date était comparée comme du texte. Les tests passent, la MR vous attend.",
            "The sorting is fixed: the date was compared as text. The tests pass, the MR waits for you."
        ),
        (settings::DETAILED, true) => tr!(
            "Le tri est corrigé : la date était comparée comme du texte. Les tests passent, la MR t'attend.",
            "The sorting is fixed: the date was compared as text. The tests pass, the MR waits for you."
        ),
        (settings::WARM, false) => tr!(
            "C'est réparé, le tri marche à nouveau ! La MR vous attend quand vous voulez.",
            "All fixed, the sorting works again! The MR is there whenever you like."
        ),
        (settings::WARM, true) => tr!(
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
    let (style, address) = (
        value(store, settings::TONE_STYLE, cx),
        value(store, settings::TONE_ADDRESS, cx),
    );
    let styles = STYLES.map(|name| {
        let (label, detail) = match name {
            settings::DIRECT => (
                "Direct".to_owned(),
                tr!(
                    "L'essentiel, en une ou deux phrases",
                    "The essential, in a sentence or two"
                ),
            ),
            settings::DETAILED => (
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
            store.update(cx, |store, cx| store.set_setting(settings::TONE_STYLE, name, cx));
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
        handle.update(cx, |store, cx| {
            store.set_setting(settings::TONE_ADDRESS, ADDRESSES[index], cx)
        });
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
                        .text_size(text::LABEL)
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
                        .text_size(text::PROSE)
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
        .chain(FREEDOMS)
        .chain([settings::DELETE_BRANCH, settings::SQUASH])
        .chain([
            SESSIONS,
            TO_REVIEW,
            KEEP_AWAKE,
            settings::TONE_STYLE,
            settings::TONE_ADDRESS,
        ])
        .find_map(|key| store.failure(&format!("setting:{key}"), fallback()))
}
