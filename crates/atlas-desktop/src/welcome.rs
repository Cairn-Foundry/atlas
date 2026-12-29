// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The welcome: five steps in the main thread that fit Atlas to the way the master works.

use adret::components::text_input::TextInput;
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FontWeight, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use crate::behaviour::{always_asked, card_row, card_title, failure, freedoms_card, tone_card, tone_summary};
use crate::model::OnboardingStep;
use crate::navigation::{ListRow, list_row, main_mark};
use crate::store::Store;
use crate::theme::Palette;
use crate::thread_card::{CARD_WIDTH, frame};
use crate::ui::{Pill, disc, link, pill};

const INSTRUCTIONS: &str = "instructions";

pub const STEPS: [OnboardingStep; 5] = [
    OnboardingStep::Discover,
    OnboardingStep::Tone,
    OnboardingStep::Autonomy,
    OnboardingStep::Habits,
    OnboardingStep::Projects,
];

fn step_text(step: OnboardingStep) -> (String, String) {
    match step {
        OnboardingStep::Discover => (
            tr!("Découvrir", "Discover"),
            tr!("Comment on travaille ensemble", "How we work together"),
        ),
        OnboardingStep::Tone => (
            tr!("Le ton", "The tone"),
            tr!("Ma façon de vous parler", "How I speak to you"),
        ),
        OnboardingStep::Autonomy => (
            tr!("L'autonomie", "Autonomy"),
            tr!("Ce que je fais sans demander", "What I do without asking"),
        ),
        OnboardingStep::Habits => (
            tr!("Les habitudes", "Habits"),
            tr!("Ce que je dois toujours suivre", "What I must always follow"),
        ),
        OnboardingStep::Projects | OnboardingStep::Done => (
            tr!("Vos projets", "Your projects"),
            tr!("Où je peux travailler", "Where I can work"),
        ),
    }
}

/// The replies offered under a step, said to Atlas as they are.
pub fn suggestions(step: OnboardingStep) -> Vec<String> {
    match step {
        OnboardingStep::Discover => vec![
            tr!("C'est quoi un channel ?", "What is a channel?"),
            tr!("Que fais-tu de mon code ?", "What do you do with my code?"),
            tr!("Et si je préfère un terminal ?", "What if I prefer a terminal?"),
        ],
        OnboardingStep::Tone => vec![
            tr!("Encore plus court", "Even shorter"),
            tr!("Contredis-moi quand il le faut", "Contradict me when needed"),
        ],
        OnboardingStep::Autonomy => vec![
            tr!("Demande-moi toujours", "Always ask me"),
            tr!("Et si tu te trompes ?", "What if you are wrong?"),
        ],
        OnboardingStep::Habits => vec![
            tr!("Que me conseilles-tu ?", "What do you advise?"),
            tr!("Moins de messages, s'il te plaît", "Fewer messages, please"),
        ],
        OnboardingStep::Projects | OnboardingStep::Done => Vec::new(),
    }
}

/// The steps in place of the channels, with the one under way.
pub fn step_list(store: &Entity<Store>, palette: &Palette, cx: &App) -> Div {
    let current = store.read(cx).factory.onboarding;
    let place = STEPS.iter().position(|step| *step == current).unwrap_or_default();
    let rows = STEPS.into_iter().enumerate().map(|(index, step)| {
        let (title, note) = step_text(step);
        let mark = if index < place {
            disc(IconName::Check, 32.0, palette.accent, gpui_kit::white())
        } else {
            div()
                .flex()
                .flex_none()
                .size(px(32.0))
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(palette.floating)
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child((index + 1).to_string())
        };
        let row = ListRow {
            id: SharedString::from(format!("step:{index}")),
            mark: mark.into_any_element(),
            title,
            note: if step == OnboardingStep::Tone && index < place {
                tone_summary(store.read(cx))
            } else {
                note
            },
            note_color: palette.muted_foreground,
            is_shown: index == place,
            is_large: false,
        };
        let store = store.clone();
        div()
            .relative()
            .flex()
            .pl(px(38.0))
            .child(crate::navigation::branch(index, palette))
            .child(list_row(row, palette, move |_, _, cx| {
                store.update(cx, |store, cx| store.set_onboarding(step, cx));
            }))
    });
    let (number, count) = (place + 1, STEPS.len());
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .p(px(10.0))
                .child(main_mark(36.0, palette))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .line_height(px(20.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr!("Fil principal", "Main thread")),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(16.0))
                                .text_color(palette.muted_foreground)
                                .child(tr!(
                                    "Mise en route, étape {number} sur {count}",
                                    "Getting started, step {number} of {count}"
                                )),
                        ),
                ),
        )
        .children(rows)
        .child(div().flex_1())
        .child(
            div()
                .px_3()
                .pb_2()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(palette.muted_foreground)
                .child(tr!(
                    "Vos channels prendront place ici. Tout se change ensuite dans les réglages, ou en me le demandant.",
                    "Your channels will take place here. Everything can change later in the settings, or by asking me."
                )),
        )
}

/// The step under way: what Atlas says and its card, in the thread.
pub struct Welcome {
    store: Entity<Store>,
    instruction: Entity<TextInput>,
}

impl Welcome {
    pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let instruction = cx.new(|cx| {
            TextInput::area(
                tr!("Ce que vous voulez, et dans quel cas", "What you want, and when"),
                2,
                cx,
            )
            .placeholder(tr!(
                "Par exemple : lance toujours les tests avant d'ouvrir une MR",
                "For example: always run the tests before opening an MR"
            ))
        });
        Self { store, instruction }
    }

    fn go(&self, id: &'static str, label: String, look: Pill, step: OnboardingStep, palette: &Palette) -> AnyElement {
        let store = self.store.clone();
        let is_forward = look == Pill::Accent;
        pill(id, label, look, false, palette, move |_, _, cx| {
            store.update(cx, |store, cx| store.set_onboarding(step, cx));
        })
        .when(is_forward, |button| {
            button.child(Icon::new(IconName::ArrowRight).color(gpui_kit::white()))
        })
        .into_any_element()
    }

    /// Keeps what is typed with the instructions every session follows.
    fn add_instruction(&mut self, cx: &mut Context<Self>) {
        let typed = self.instruction.read(cx).text().trim().to_owned();
        if typed.is_empty() {
            return;
        }
        let held = self
            .store
            .read(cx)
            .factory
            .setting(INSTRUCTIONS)
            .unwrap_or_default()
            .to_owned();
        let next = if held.is_empty() {
            typed
        } else {
            format!("{held}\n{typed}")
        };
        self.store
            .update(cx, |store, cx| store.set_setting(INSTRUCTIONS, next, cx));
        self.instruction.update(cx, |field, cx| field.set_text("", cx));
    }

    fn discover(&self, palette: &Palette) -> Vec<AnyElement> {
        let lines = [
            (
                tr!("Vous demandez", "You ask"),
                tr!("Le tri des commandes est faux.", "The orders are sorted wrong."),
            ),
            (
                tr!("J'ouvre un channel", "I open a channel"),
                tr!(
                    "Il garde tout le contexte du sujet. Des agents y travaillent.",
                    "It keeps the whole context of the topic. Agents work in it."
                ),
            ),
            (
                tr!("Je vous demande si besoin", "I ask you when needed"),
                tr!(
                    "Une carte, une question, l'option que je conseille.",
                    "A card, a question, the option I advise."
                ),
            ),
            (
                tr!("Vous relisez et vous mergez", "You review and you merge"),
                tr!(
                    "Rien ne part sans votre accord.",
                    "Nothing leaves without your approval."
                ),
            ),
        ];
        let card = frame(palette)
            .child(card_title(tr!(
                "Un exemple, du bug au merge",
                "An example, from bug to merge"
            )))
            .children(lines.map(|(title, detail)| card_row(title, Some(detail), None, palette)));
        vec![card.into_any_element()]
    }

    fn habits(&self, palette: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let held = self
            .store
            .read(cx)
            .factory
            .setting(INSTRUCTIONS)
            .unwrap_or_default()
            .to_owned();
        let kept = (!held.is_empty()).then(|| {
            let store = self.store.clone();
            let lines = held.lines().map(|line| {
                div()
                    .px_5()
                    .py_3()
                    .border_t_1()
                    .border_color(palette.line)
                    .child(line.to_owned())
            });
            frame(palette)
                .child(
                    card_title(tr!("Ce que je suis déjà", "What I already follow"))
                        .flex()
                        .justify_between()
                        .child(
                            link(
                                "clear-instructions".to_owned(),
                                tr!("Tout retirer", "Remove all"),
                                palette,
                            )
                            .on_click(move |_, _, cx| {
                                store.update(cx, |store, cx| store.set_setting(INSTRUCTIONS, "", cx));
                            }),
                        ),
                )
                .children(lines)
                .into_any_element()
        });
        let add = frame(palette).child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap_3()
                .p_5()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr!("Ce que vous voulez, et dans quel cas", "What you want, and when")),
                )
                .child(self.instruction.clone())
                .child(pill(
                    "add-instruction",
                    tr!("Ajouter", "Add"),
                    Pill::Quiet,
                    false,
                    palette,
                    cx.listener(|this, _, _, cx| this.add_instruction(cx)),
                )),
        );
        kept.into_iter().chain([add.into_any_element()]).collect()
    }

    fn projects(&self, palette: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let projects = &self.store.read(cx).factory.projects;
        let rows = projects
            .iter()
            .map(|project| card_row(project.name.clone(), Some(project.path.clone()), None, palette));
        let empty = projects.is_empty().then(|| {
            card_row(
                tr!("Aucun projet pour l'instant", "No project yet"),
                Some(tr!(
                    "Écrivez-moi le chemin d'un dossier ci-dessous, je l'ajoute.",
                    "Write me the path of a folder below, I add it."
                )),
                None,
                palette,
            )
        });
        let card = frame(palette)
            .child(card_title(tr!("Projets", "Projects")))
            .children(rows)
            .children(empty);
        vec![card.into_any_element()]
    }
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        let step = self.store.read(cx).factory.onboarding;
        let said = match step {
            OnboardingStep::Discover => tr!(
                "Bonjour, je suis Atlas. Vous me parlez ici, je prépare le travail et je m'arrête aux décisions qui comptent.",
                "Hello, I am Atlas. You talk to me here, I prepare the work and I stop at the decisions that matter."
            ),
            OnboardingStep::Tone => tr!(
                "Comment voulez-vous que je vous parle ?",
                "How do you want me to speak to you?"
            ),
            OnboardingStep::Autonomy => tr!(
                "Voici ce que je peux faire sans vous demander. Coupez ce qui vous gêne, vous pourrez y revenir.",
                "Here is what I can do without asking you. Turn off what bothers you, you can come back to it."
            ),
            OnboardingStep::Habits => tr!(
                "Que dois-je toujours suivre, et dans quel cas ? Écrivez-le comme vous le diriez.",
                "What must I always follow, and in which case? Write it as you would say it."
            ),
            OnboardingStep::Projects | OnboardingStep::Done => tr!(
                "Dernière étape. Voici les dossiers dans lesquels je peux travailler.",
                "Last step. Here are the folders I can work in."
            ),
        };
        let cards = match step {
            OnboardingStep::Discover => self.discover(&palette),
            OnboardingStep::Tone => vec![tone_card(&self.store, &palette, cx).into_any_element()],
            OnboardingStep::Autonomy => vec![
                freedoms_card(&self.store, &palette, cx).into_any_element(),
                always_asked(&palette).into_any_element(),
            ],
            OnboardingStep::Habits => self.habits(&palette, cx),
            OnboardingStep::Projects | OnboardingStep::Done => self.projects(&palette, cx),
        };
        let place = STEPS.iter().position(|known| *known == step).unwrap_or_default();
        let next = STEPS.get(place + 1).copied().unwrap_or(OnboardingStep::Done);
        let label = match step {
            OnboardingStep::Discover => tr!("Commencer", "Start"),
            OnboardingStep::Projects => tr!("Ouvrir mon fil principal", "Open my main thread"),
            _ => tr!("Continuer", "Continue"),
        };
        let back = place
            .checked_sub(1)
            .map(|previous| self.go("back", tr!("Retour", "Back"), Pill::Quiet, STEPS[previous], &palette));
        let store = self.store.read(cx);
        let failure = failure(store).or_else(|| {
            let fallback = tr!("L'étape n'a pas été enregistrée.", "The step was not saved.");
            store.failure("onboarding", fallback)
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(CARD_WIDTH))
            .gap_4()
            .child(
                div().flex().child(
                    div()
                        .min_w_0()
                        .rounded(px(20.0))
                        .rounded_bl(px(6.0))
                        .bg(palette.bubble)
                        .px_4()
                        .py_3()
                        .text_size(px(15.0))
                        .line_height(px(22.0))
                        .child(said),
                ),
            )
            .children(cards)
            .children(failure.map(|failure| {
                div()
                    .text_size(px(13.0))
                    .text_color(palette.blocked_text)
                    .child(failure)
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.go("next", label, Pill::Accent, next, &palette))
                    .children(back),
            )
    }
}
