// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The general tab of the settings: language, theme, welcome, version and updates.

use adret::components::choice::Switch;
use atlas_i18n::{Language, tr};
use atlas_link::routes;
use atlas_link::settings::{KEEP_AWAKE, label};
use gpui_kit::{
    Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, StatefulInteractiveElement, Styled,
    div,
};
use serde_json::json;

use super::rows::{muted_line, setting_row};
use super::{Loaded, SettingsView};
use crate::behaviour::{awake_choice, awake_text};
use crate::factory::count_with;
use crate::model::{AgentStatus, OnboardingStep};
use crate::preferences::Preferences;
use crate::theme::{self, MONO_FONT, Palette, text};
use crate::ui::{ButtonVariant, KeyboardStop as _, Pill, button, pill, segments};
use crate::updater::{Phase, Updater};

impl SettingsView {
    fn choose_language(&self, language: Language, cx: &mut Context<Self>) {
        let previous = atlas_i18n::current();
        if language == previous {
            return;
        }
        self.store.update(cx, |store, cx| store.show_language(language, cx));
        let body = json!({ "language": language });
        let answer = self
            .store
            .read(cx)
            .request(cx, move |client| client.post(routes::LANGUAGE, Some(&body)));
        let store = self.store.downgrade();
        cx.spawn(async move |_, cx| {
            // The daemon refused: its language is still the one before.
            if answer.await.is_err() {
                let _ = store.update(cx, |store, cx| store.show_language(previous, cx));
            }
        })
        .detach();
    }

    fn update_row(&self, is_first: bool, palette: &Palette, cx: &Context<Self>) -> Div {
        let updater = self.updater.read(cx);
        let is_idle = updater.phase == Phase::Idle;
        let status = if !updater.is_enabled() {
            tr!(
                "Cette version d'Atlas ne reçoit pas de mises à jour.",
                "This build of Atlas receives no updates."
            )
        } else if let Some(progress) = updater.progress() {
            progress
        } else if updater.phase == Phase::Checking {
            tr!("Recherche en cours...", "Checking...")
        } else if let Some(available) = &updater.available {
            tr!("Atlas {} est disponible.", "Atlas {} is available.", available.version)
        } else if let Some(checked_at) = updater.checked_at {
            let time = checked_at.format("%H:%M");
            tr!(
                "Atlas est à jour. Dernière vérification à {time}.",
                "Atlas is up to date. Last checked at {time}."
            )
        } else {
            tr!(
                "Atlas cherche une nouvelle version au démarrage, puis toutes les six heures.",
                "Atlas looks for a new version at start, then every six hours."
            )
        };
        let working = count_with(&self.store.read(cx).factory.agents, AgentStatus::Working);
        let stopped = match working {
            _ if !is_idle || updater.available.is_none() => None,
            0 => None,
            1 => Some(tr!(
                "L'agent au travail sera arrêté ; vous pourrez le reprendre après le redémarrage.",
                "The agent at work will be stopped; you can resume it after the restart."
            )),
            _ => Some(tr!(
                "Les {working} agents au travail seront arrêtés ; vous pourrez les reprendre après le redémarrage.",
                "The {working} agents at work will be stopped; you can resume them after the restart."
            )),
        };
        let release_page = updater
            .available
            .as_ref()
            .and_then(|available| available.release_page.clone());
        let hover = palette.muted_foreground;
        let about = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                muted_line(status, palette)
                    .flex()
                    .flex_wrap()
                    .gap_x_1()
                    .children(release_page.map(|page| {
                        div()
                            .id("release-page")
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.foreground)
                            .underline()
                            .cursor_pointer()
                            .keyboard_stop(palette)
                            .role(Role::Link)
                            .hover(move |style| style.text_color(hover))
                            .on_click(move |_, _, cx| cx.open_url(&page))
                            .child(tr!("Voir les nouveautés", "See what's new"))
                    })),
            )
            .children(stopped.map(|stopped| muted_line(stopped, palette).text_color(palette.waiting_text)))
            .children(
                updater
                    .failure
                    .clone()
                    .map(|failure| muted_line(failure, palette).text_color(palette.blocked_text)),
            );
        let control = if updater.available.is_some() {
            pill(
                "install-update",
                tr!("Installer et redémarrer", "Install and restart"),
                Pill::Accent,
                !is_idle,
                palette,
                cx.listener(|this, _, _, cx| this.updater.update(cx, Updater::install)),
            )
            .into_any_element()
        } else {
            button(
                "check-update",
                tr!("Rechercher", "Check now"),
                ButtonVariant::Outline,
                !is_idle,
                cx.listener(|this, _, _, cx| this.updater.update(cx, |updater, cx| updater.check(false, cx))),
            )
            .into_any_element()
        };
        setting_row(
            tr!("Mise à jour", "Update"),
            about,
            updater.is_enabled().then_some(control),
            is_first,
            palette,
        )
    }

    /// None on Windows, which Atlas does not know how to keep awake.
    fn keep_awake_row(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        if cfg!(windows) {
            return None;
        }
        let title = label(KEEP_AWAKE);
        let refused = self.store.read(cx).failure(
            &format!("setting:{KEEP_AWAKE}"),
            tr!("Le réglage n'a pas été enregistré.", "The setting was not saved."),
        );
        let about = match refused {
            Some(refused) => muted_line(refused, palette).text_color(palette.blocked_text),
            None => muted_line(awake_text(self.store.read(cx)), palette),
        };
        let control = awake_choice(&self.store, cx);
        Some(setting_row(title, about, Some(control), false, palette))
    }

    pub(super) fn general(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let languages = segments(
            "language",
            tr!("Langue", "Language"),
            ["Français".to_owned(), "English".to_owned()],
            Language::ALL
                .iter()
                .position(|language| *language == atlas_i18n::current()),
            cx.listener(|this, picked: &usize, _, cx| this.choose_language(Language::ALL[*picked], cx)),
        );
        let themes = segments(
            "theme",
            tr!("Thème", "Theme"),
            [tr!("Clair", "Light"), tr!("Sombre", "Dark")],
            Some(usize::from(palette.is_dark)),
            |picked, _, cx| {
                let is_dark = *picked == 1;
                Preferences::change(cx, |preferences| preferences.is_dark = Some(is_dark));
                theme::show(is_dark, cx);
            },
        );
        let highlight_label = tr!("Coloration du code", "Code highlighting");
        let highlight = Switch::new(
            "code-highlighting",
            highlight_label.clone(),
            Preferences::of(cx).is_code_colored,
        )
        .without_label()
        .on_change(|is_on, _, cx| {
            Preferences::change(cx, |preferences| preferences.is_code_colored = is_on);
            cx.refresh_windows();
        });
        let version = match &self.version {
            Loaded::Loading => "...".to_owned(),
            Loaded::Failed => tr!("Inconnue", "Unknown"),
            Loaded::Read(health) => format!("Atlas {}", health.version),
        };
        let version = div()
            .font_family(MONO_FONT)
            .text_size(text::LABEL)
            .text_color(palette.subtle)
            .child(version);
        let has_update = self.updater.read(cx).available.is_some();
        div()
            .flex()
            .flex_col()
            .px_6()
            .py_2()
            // What the button of the rail leads to: in sight without scrolling.
            .children(has_update.then(|| self.update_row(true, palette, cx)))
            .child(setting_row(
                tr!("Langue", "Language"),
                muted_line(
                    tr!(
                        "La langue de l'interface, de l'orchestrateur et des agents.",
                        "The language of the interface, the orchestrator and the agents."
                    ),
                    palette,
                ),
                Some(languages.into_any_element()),
                !has_update,
                palette,
            ))
            .child(setting_row(
                tr!("Thème", "Theme"),
                muted_line(tr!("Retenu sur cette machine.", "Kept on this machine."), palette),
                Some(themes.into_any_element()),
                false,
                palette,
            ))
            .child(setting_row(
                highlight_label,
                muted_line(
                    tr!(
                        "Les couleurs de chaque langage dans les changements d'une MR.",
                        "The colours of each language in the changes of an MR."
                    ),
                    palette,
                ),
                Some(highlight.into_any_element()),
                false,
                palette,
            ))
            .children(self.keep_awake_row(palette, cx))
            .child(setting_row(
                tr!("Accueil", "Welcome"),
                muted_line(
                    tr!(
                        "Les cinq étapes de la mise en route, avec vos réglages actuels.",
                        "The five steps of getting started, with your current settings."
                    ),
                    palette,
                ),
                Some(
                    button(
                        "replay-welcome",
                        tr!("Rejouer l'accueil", "Play the welcome again"),
                        ButtonVariant::Outline,
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |store, cx| {
                                store.set_onboarding(OnboardingStep::Discover, cx);
                                store.open_thread(None, cx);
                            });
                        }),
                    )
                    .into_any_element(),
                ),
                false,
                palette,
            ))
            .child(setting_row(
                "Version".to_owned(),
                muted_line(
                    tr!("La version d'Atlas qui tourne.", "The version of Atlas that runs."),
                    palette,
                ),
                Some(version.into_any_element()),
                false,
                palette,
            ))
            .children((!has_update).then(|| self.update_row(false, palette, cx)))
    }
}
