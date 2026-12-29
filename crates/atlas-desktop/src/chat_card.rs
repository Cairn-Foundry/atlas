// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cards of the thread: what an agent asks, delivers or is blocked on, its merge requests, a catalogue change.

use adret::metrics::radius;
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, App, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, WeakEntity, div, prelude::FluentBuilder, px,
};

use crate::icons::{self, Icon, icon};
use crate::markdown::{is_external_link, markdown};
use crate::merge_requests;
use crate::model::{
    AgentView, CardStep, CatalogueChange, CatalogueDecision, ChatMessage, MergeRequestState, MergeRequestView,
    MessageAction, MessageKind, PipelineState, StepState,
};
use crate::recap::{feedback_loop_line, pipeline_dot};
use crate::store::{Call, Section, Store};
use crate::theme::{MONO_FONT, Palette, text};
use crate::thread::Thread;
use crate::ui::{ButtonVariant, KeyboardStop as _, button, call_button, pulsing_dot, tip};

/// The corners of a row under the pointer, set in from the edge of its card.
const ROW_RADIUS: Pixels = px(12.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Neutral,
    Working,
    Waiting,
    Blocked,
    Success,
}

impl Tone {
    fn color(self, palette: &Palette) -> Hsla {
        match self {
            Self::Neutral => palette.muted_foreground,
            Self::Working => palette.working,
            Self::Waiting => palette.waiting,
            Self::Blocked => palette.blocked,
            Self::Success => palette.success,
        }
    }
}

/// The frame every card shares: its state and ticket, its text, full-width rows, then its actions.
struct Card {
    icon: Icon,
    tone: Tone,
    /// What the card is, in a word or two.
    state: String,
    ticket_ref: Option<String>,
    /// The agent whose session the header opens.
    agent_id: Option<String>,
    body: Vec<AnyElement>,
    rows: Vec<AnyElement>,
    footer: Vec<AnyElement>,
}

impl Card {
    fn render(self, message_id: &str, store: &Entity<Store>, palette: &Palette) -> AnyElement {
        let header = div()
            .id(SharedString::from(format!("card:{message_id}")))
            .flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(6.0))
            .px_3()
            .pt(px(10.0))
            .text_size(text::SMALL)
            .line_height(px(16.0))
            .child(div().text_color(self.tone.color(palette)).child(icon(self.icon, 14.0)))
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.state),
            )
            .children(self.ticket_ref.map(|ticket_ref| {
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(MONO_FONT)
                    .text_size(text::TINY)
                    .text_color(palette.muted_foreground)
                    .child(ticket_ref)
            }))
            .when_some(self.agent_id, |header, agent_id| {
                let (store, strong) = (store.clone(), palette.foreground);
                header
                    .cursor_pointer()
                    .keyboard_stop(palette)
                    .group("session")
                    .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_agent(&agent_id, cx)))
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(2.0))
                            .text_size(px(11.5))
                            .text_color(palette.muted_foreground)
                            .group_hover("session", move |style| style.text_color(strong))
                            .child("Session")
                            .child(
                                div()
                                    .relative()
                                    .left_0()
                                    .group_hover("session", |style| style.left(px(2.0)))
                                    .child(icon(icons::CHEVRON_RIGHT, 12.0)),
                            ),
                    )
            });
        let has_body = !self.body.is_empty();
        let has_footer = !self.footer.is_empty();
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(20.0))
            .border_1()
            .border_color(palette.line)
            .bg(palette.background)
            .child(header)
            .when(has_body, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .gap(px(2.0))
                        .px_3()
                        .pt(px(6.0))
                        .pb_3()
                        .text_size(text::LABEL)
                        .line_height(px(20.0))
                        .children(self.body),
                )
            })
            .children(self.rows)
            .when(has_footer, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .min_h(px(44.0))
                        .items_center()
                        .justify_end()
                        .gap_1()
                        .border_t_1()
                        .border_color(palette.line)
                        .py(px(7.0))
                        .pl_3()
                        .pr_2()
                        .children(self.footer),
                )
            })
            .into_any_element()
    }
}

fn card_title(text: String) -> AnyElement {
    div()
        .text_size(px(13.5))
        .line_height(px(19.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
        .into_any_element()
}

fn card_text(text: String, palette: &Palette) -> AnyElement {
    div().text_color(palette.subtle).child(text).into_any_element()
}

fn look(kind: MessageKind) -> (Icon, Tone) {
    match kind {
        MessageKind::Text | MessageKind::Card | MessageKind::Notice => (icons::NOTE, Tone::Neutral),
        MessageKind::Launch => (icons::LAUNCH, Tone::Working),
        MessageKind::Decision => (icons::DECISION, Tone::Neutral),
        MessageKind::Workflow => (icons::WORKFLOW, Tone::Neutral),
        MessageKind::Question => (icons::QUESTION, Tone::Waiting),
        MessageKind::Blocked => (icons::BLOCKED, Tone::Blocked),
        MessageKind::Plan => (icons::PLAN, Tone::Waiting),
        MessageKind::Hold => (icons::PAUSE, Tone::Waiting),
        MessageKind::RepoUndeclared => (icons::REPOSITORY, Tone::Waiting),
        MessageKind::Note => (icons::NOTE, Tone::Working),
        MessageKind::MergeRequest => (icons::MERGE_REQUEST, Tone::Neutral),
        MessageKind::Catalogue => (icons::CATALOGUE, Tone::Working),
        MessageKind::Delivered => (icons::CHECK, Tone::Success),
        MessageKind::Broadcast => (icons::CHECK, Tone::Neutral),
        MessageKind::SessionFailed
        | MessageKind::InstallFailed
        | MessageKind::OrchestratorError
        | MessageKind::CatalogueRejected => (icons::WARNING, Tone::Blocked),
    }
}

fn state_label(kind: MessageKind) -> String {
    match kind {
        MessageKind::Text | MessageKind::Card | MessageKind::Notice | MessageKind::OrchestratorError => {
            "Atlas".to_owned()
        }
        MessageKind::Launch => tr!("Lancement", "Launch"),
        MessageKind::Decision => tr!("Décision", "Decision"),
        MessageKind::Workflow => tr!("Parcours modifié", "Workflow changed"),
        MessageKind::MergeRequest => "Merge request".to_owned(),
        MessageKind::Question => "Question".to_owned(),
        MessageKind::Blocked => tr!("Bloqué", "Blocked"),
        MessageKind::Plan => "Plan".to_owned(),
        MessageKind::Hold => tr!("En pause", "On hold"),
        MessageKind::SessionFailed => tr!("Session fermée", "Session closed"),
        MessageKind::RepoUndeclared => tr!("Dépôt", "Repository"),
        MessageKind::Note => tr!("Mémoire", "Memory"),
        MessageKind::Catalogue | MessageKind::CatalogueRejected => "Catalogue".to_owned(),
        MessageKind::Delivered => tr!("Livré", "Delivered"),
        MessageKind::InstallFailed => tr!("Installation", "Install"),
        MessageKind::Broadcast => tr!("Diffusion", "Broadcast"),
    }
}

/// What a card says: its own sentences where it has some, else the text of the message.
#[derive(Debug, Default, PartialEq, Eq)]
struct Copy {
    title: Option<String>,
    text: Option<String>,
    /// A command, a path or an error, in the code font.
    code: Option<String>,
    /// What the master is asked to keep, set apart from the question.
    quote: Option<String>,
    /// Whether the message itself, in Markdown, is what the card says.
    has_message: bool,
}

fn delivered_copy(request_count: usize, reserve: Option<String>) -> Copy {
    let Some(reason) = reserve else {
        return Copy {
            title: Some(match request_count {
                0 => tr!("Le travail attend votre relecture", "The work waits for your review"),
                1 => tr!("La MR attend votre relecture", "The MR waits for your review"),
                _ => tr!("Les MR attendent votre relecture", "The MRs wait for your review"),
            }),
            ..Copy::default()
        };
    };
    Copy {
        title: Some(match request_count {
            0 => tr!("Le travail est terminé", "The work is done"),
            1 => tr!("La MR est ouverte", "The MR is open"),
            _ => tr!("Les MR sont ouvertes", "The MRs are open"),
        }),
        text: Some(tr!("Mais {reason}.", "But {reason}.")),
        ..Copy::default()
    }
}

fn copy(kind: MessageKind, message: &ChatMessage, note: Option<(&Option<String>, &String)>) -> Copy {
    let detail = message.card.as_ref().and_then(|card| card.detail.clone());
    let says = |title: String| Copy {
        title: Some(title),
        ..Copy::default()
    };
    let explains = |title: String, text: String| Copy {
        text: Some(text),
        ..says(title)
    };
    match kind {
        MessageKind::Question => explains(
            tr!("L'agent a besoin de votre aide", "The agent needs your help"),
            tr!(
                "Sa question est dans le terminal de sa session.",
                "Its question is in the terminal of its session."
            ),
        ),
        MessageKind::Blocked => explains(
            tr!("L'agent est bloqué", "The agent is blocked"),
            tr!(
                "Il a besoin de votre aide pour continuer.",
                "It needs your help to go on."
            ),
        ),
        MessageKind::Plan => says(tr!(
            "Le plan attend votre validation",
            "The plan waits for your validation"
        )),
        MessageKind::Hold => Copy {
            text: detail,
            ..says(tr!("Que voulez-vous faire ?", "What do you want to do?"))
        },
        MessageKind::SessionFailed => Copy {
            code: detail,
            ..says(tr!("La session n'a pas pu s'ouvrir", "The session could not open"))
        },
        MessageKind::RepoUndeclared => {
            let repo = detail.unwrap_or_default();
            explains(
                tr!("{repo} n'est pas un projet déclaré", "{repo} is not a declared project"),
                tr!(
                    "Donnez son chemin à l'orchestrateur pour l'ajouter.",
                    "Give its path to the orchestrator to add it."
                ),
            )
        }
        MessageKind::Note if note.is_some() => {
            let (repo, note) = note.unzip();
            Copy {
                quote: note.cloned(),
                ..says(match repo.and_then(Option::as_ref) {
                    None => tr!("Retenir pour tous les projets ?", "Remember for all projects?"),
                    Some(repo) => tr!("Retenir pour le projet {repo} ?", "Remember for the project {repo}?"),
                })
            }
        }
        MessageKind::Delivered if message.actions.contains(&MessageAction::Deliveries) => explains(
            tr!("La review est prête", "The review is ready"),
            tr!(
                "Les remarques et le risque sont dans Livraison.",
                "The findings and the risk are under Deliveries."
            ),
        ),
        MessageKind::Delivered => {
            let count = message.card.as_ref().map_or(0, |card| card.merge_requests.len());
            delivered_copy(count, detail)
        }
        MessageKind::InstallFailed => Copy {
            code: detail,
            ..explains(
                tr!(
                    "Les dépendances ne sont pas installées",
                    "The dependencies are not installed"
                ),
                tr!(
                    "L'agent les installera lui-même.",
                    "The agent will install them itself."
                ),
            )
        },
        _ => Copy {
            has_message: true,
            ..Copy::default()
        },
    }
}

/// The workflow as one thin bar, a segment per step, with the current one named under it.
fn step_progress(message_id: &str, steps: &[CardStep], palette: &Palette) -> AnyElement {
    let current = steps.iter().position(|step| step.state == StepState::Current);
    let segments = steps.iter().enumerate().map(|(index, step)| {
        let state = match step.state {
            StepState::Upcoming => tr!("à venir", "upcoming"),
            StepState::Current => tr!("en cours", "in progress"),
            StepState::Done => tr!("terminée", "done"),
            StepState::Skipped => tr!("retirée", "removed"),
            StepState::External => tr!("hors Atlas", "outside Atlas"),
        };
        let segment = div()
            .id(SharedString::from(format!("segment:{message_id}:{index}")))
            .h(px(3.0))
            .flex_1()
            .min_w_0()
            .tooltip(tip(format!("{} ({state})", step.name)));
        match step.state {
            StepState::Upcoming => segment.rounded(radius::MARK).bg(palette.line),
            StepState::Current => segment.rounded(radius::MARK).bg(palette.working),
            StepState::Done | StepState::External => segment.rounded(radius::MARK).bg(palette.slot),
            StepState::Skipped => segment.border_t(px(3.0)).border_dashed().border_color(palette.slot),
        }
    });
    div()
        .mt_2()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().flex().gap(px(3.0)).children(segments))
        .children(current.map(|index| {
            let (step, total) = (index + 1, steps.len());
            div()
                .flex()
                .justify_between()
                .gap_2()
                .text_size(px(11.5))
                .line_height(px(16.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(steps[index].name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.muted_foreground)
                        .child(tr!("étape {step} sur {total}", "step {step} of {total}")),
                )
        }))
        .into_any_element()
}

/// What the card asks to do in the session, for the kinds that call the master into it.
fn session_call(kind: MessageKind) -> Option<String> {
    match kind {
        MessageKind::Question => Some(tr!("Répondre", "Answer")),
        MessageKind::Blocked => Some(tr!("Voir le blocage", "See what blocks it")),
        MessageKind::Plan => Some(tr!("Relire le plan", "Read the plan")),
        _ => None,
    }
}

/// The actions at the foot of a card, the one that moves forward last and set apart. Opening the
/// session is the header's, except where the card calls the master into it.
fn actions(message: &ChatMessage, kind: MessageKind, store: &Entity<Store>, cx: &App) -> Vec<AnyElement> {
    let mut shown: Vec<_> = message
        .actions
        .iter()
        .filter(|action| match action {
            MessageAction::ApplyCatalogueChange { .. } | MessageAction::Undo { .. } => false,
            MessageAction::Session => session_call(kind).is_some(),
            _ => true,
        })
        .collect();
    shown.sort_by_key(|action| !matches!(action, MessageAction::Archive));
    let last = shown.len().saturating_sub(1);
    shown
        .into_iter()
        .enumerate()
        .filter_map(|(index, action)| {
            let is_main = index == last && !matches!(action, MessageAction::Archive);
            let look = if is_main {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Ghost
            };
            let id = SharedString::from(format!("action:{}:{index}", message.id));
            let handle = store.clone();
            let call_agent = |verb: &'static str, action: &'static str, label: String, is_single_use: bool| {
                let agent_id = message.agent_id.clone()?;
                let (key, handle) = (format!("{verb}:{agent_id}"), store.clone());
                let on_click = {
                    let key = key.clone();
                    move |_: &gpui_kit::ClickEvent, _: &mut gpui_kit::Window, cx: &mut App| {
                        let agent_id = agent_id.clone();
                        handle.update(cx, |store, cx| {
                            store.act(key.clone(), cx, move |client| client.agent_action(&agent_id, action));
                        });
                    }
                };
                Some(call_button(key, label, look, is_single_use, store.read(cx), on_click))
            };
            let shown = match action {
                MessageAction::Link { label, url } => {
                    let url = url.clone();
                    button(id, label.clone(), look, !is_external_link(&url), move |_, _, cx| {
                        cx.open_url(&url);
                    })
                }
                MessageAction::SaveNote { repo, note } => {
                    let (key, repo, note) = (format!("note:{}", message.id), repo.clone(), note.clone());
                    let call_key = key.clone();
                    let label = tr!("Retenir", "Remember");
                    call_button(key, label, look, true, store.read(cx), move |_, _, cx| {
                        let (repo, note) = (repo.clone(), note.clone());
                        handle.update(cx, |store, cx| {
                            store.act(call_key.clone(), cx, move |client| {
                                client.save_note(repo.as_deref(), &note)
                            });
                        });
                    })
                }
                MessageAction::Session => {
                    let agent_id = message.agent_id.clone()?;
                    button(id, session_call(kind)?, look, false, move |_, _, cx| {
                        handle.update(cx, |store, cx| store.open_agent(&agent_id, cx));
                    })
                }
                MessageAction::Resume => call_agent(
                    "resume",
                    routes::AGENT_RESUME,
                    tr!("Rouvrir la session", "Reopen the session"),
                    false,
                )?,
                MessageAction::Archive => {
                    call_agent("archive", routes::AGENT_ARCHIVE, tr!("Archiver", "Archive"), true)?
                }
                MessageAction::Channel { channel_id } => {
                    let channel_id = channel_id.clone();
                    let label = tr!("Ouvrir le channel", "Open the channel");
                    button(id, label, look, false, move |_, _, cx| {
                        handle.update(cx, |store, cx| store.open_channel(&channel_id, cx));
                    })
                }
                MessageAction::Tasks => {
                    let label = tr!("Voir les tâches", "See the tasks");
                    button(id, label, look, false, move |_, _, cx| {
                        handle.update(cx, |store, cx| store.show_section(Section::Tasks, cx));
                    })
                }
                MessageAction::Deliveries => {
                    let label = tr!("Lire la review", "Read the review");
                    let url = message
                        .card
                        .as_ref()
                        .and_then(|card| card.merge_requests.first().cloned());
                    button(id, label, look, false, move |_, _, cx| {
                        handle.update(cx, |store, cx| store.open_delivery(url.clone(), cx));
                    })
                }
                MessageAction::ApplyCatalogueChange { .. } | MessageAction::Habits | MessageAction::Undo { .. } => {
                    return None;
                }
            };
            Some(shown.into_any_element())
        })
        .collect()
}

/// Any message that calls for a card, apart from merge requests and the catalogue.
fn plain_card(message: &ChatMessage, store: &Entity<Store>, palette: &Palette, cx: &App) -> Card {
    let note = message.actions.iter().find_map(|action| match action {
        MessageAction::SaveNote { repo, note } => Some((repo, note)),
        _ => None,
    });
    // A proposed note stored before notes had a kind of their own still gets their card.
    let kind = if note.is_some() {
        MessageKind::Note
    } else {
        message.kind
    };
    let copy = copy(kind, message, note);
    let card = message.card.as_ref();
    let is_reserved = kind == MessageKind::Delivered && card.is_some_and(|card| card.detail.is_some());
    let (icon, tone) = if is_reserved {
        (icons::WARNING, Tone::Waiting)
    } else {
        look(kind)
    };
    let factory = &store.read(cx).factory;
    let body = [
        copy.title.map(card_title),
        copy.text.map(|text| card_text(text, palette)),
        copy.code.map(|code| {
            div()
                .font_family(MONO_FONT)
                .text_size(px(11.5))
                .line_height(px(18.0))
                .text_color(palette.muted_foreground)
                .child(code)
                .into_any_element()
        }),
        copy.quote.map(|quote| {
            div()
                .mt_1()
                .rounded(radius::CONTROL)
                .bg(palette.secondary)
                .px(px(10.0))
                .py(px(6.0))
                .text_size(px(12.5))
                .line_height(px(19.0))
                .child(quote)
                .into_any_element()
        }),
        copy.has_message.then(|| {
            let id = format!("message:{}", message.id);
            markdown(id, &message.text, &factory.agents, &factory.projects, store).into_any_element()
        }),
        card.filter(|card| !card.steps.is_empty())
            .map(|card| step_progress(&message.id, &card.steps, palette)),
    ];
    Card {
        icon,
        tone,
        state: if is_reserved {
            tr!("Livré avec réserve", "Delivered with a reservation")
        } else {
            state_label(kind)
        },
        ticket_ref: card.and_then(|card| card.ticket_ref.clone()),
        // A session that could not open has none to show: the card offers to reopen it.
        agent_id: message.agent_id.clone().filter(|_| kind != MessageKind::SessionFailed),
        body: body.into_iter().flatten().collect(),
        rows: Vec::new(),
        footer: actions(message, kind, store, cx),
    }
}

/// Where a merge request stands, in one line: its number, its state, its pipeline, its threads.
fn describe(request: &MergeRequestView) -> String {
    [
        Some(merge_requests::reference(request)),
        request
            .state
            .filter(|state| *state != MergeRequestState::Open)
            .map(merge_requests::state_label),
        request.pipeline.map(merge_requests::pipeline_label),
        Some(merge_requests::progress(request)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

fn merge_request_row(message_id: &str, url: &str, request: Option<&MergeRequestView>, palette: &Palette) -> AnyElement {
    let (opened, hover) = (url.to_owned(), palette.card_foot);
    let row = div()
        .id(SharedString::from(format!("row:{message_id}:{url}")))
        .flex()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2()
        .rounded(ROW_RADIUS)
        .px_2()
        .py_1()
        .hover(move |style| style.bg(hover))
        .when(is_external_link(url), |row| {
            row.cursor_pointer()
                .keyboard_stop(palette)
                .on_click(move |_, _, cx| cx.open_url(&opened))
        });
    let line = div().border_t_1().border_color(palette.line).p_1();
    let Some(request) = request else {
        let row = row
            .text_size(text::SMALL)
            .child(div().min_w_0().truncate().child(url.to_owned()));
        return line.child(row).into_any_element();
    };
    let row = row
        .children(request.pipeline.map(|pipeline| match pipeline {
            // Amber here: nothing else in the thread tells it apart from one without a result.
            PipelineState::Running => pulsing_dot(7.0, palette.waiting),
            _ => pipeline_dot(pipeline, 7.0, palette),
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .children(request.title.clone().map(|title| {
                    div()
                        .truncate()
                        .text_size(px(12.5))
                        .line_height(px(19.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title)
                }))
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(11.5))
                        .line_height(px(18.0))
                        .text_color(palette.muted_foreground)
                        .child(describe(request)),
                )
                .children(request.read_error.clone().map(|error| {
                    div()
                        .text_size(text::SMALL)
                        .text_color(palette.blocked_text)
                        .child(tr!("Lecture impossible : {error}", "Cannot be read: {error}"))
                })),
        )
        .child(
            div()
                .text_color(palette.muted_foreground)
                .child(icon(icons::CHEVRON_RIGHT, 12.0)),
        );
    line.child(row).into_any_element()
}

/// The merge requests an agent opened, followed live: pipeline, threads, loop.
fn merge_requests_card(message: &ChatMessage, agent: Option<&AgentView>, store: &Store, palette: &Palette) -> Card {
    let card = message.card.as_ref();
    let urls = card.map(|card| card.merge_requests.as_slice()).unwrap_or_default();
    let rows = urls.iter().map(|url| {
        // Once the agent is archived only the links stay.
        let request = agent.and_then(|agent| agent.merge_requests.iter().find(|request| request.url == *url));
        merge_request_row(&message.id, url, request, palette)
    });
    let following = agent
        .and_then(|agent| merge_requests::feedback_loop(agent, &store.factory.bricks))
        .map(|found| {
            div()
                .border_t_1()
                .border_color(palette.line)
                .px_3()
                .py_2()
                .child(feedback_loop_line(&found, palette))
                .into_any_element()
        });
    // The header has no padding under it of its own.
    let space = div().h(px(10.0)).into_any_element();
    Card {
        icon: icons::MERGE_REQUEST,
        tone: Tone::Neutral,
        state: state_label(MessageKind::MergeRequest),
        ticket_ref: card.and_then(|card| card.ticket_ref.clone()),
        agent_id: message.agent_id.clone(),
        body: Vec::new(),
        rows: std::iter::once(space).chain(rows).chain(following).collect(),
        footer: Vec::new(),
    }
}

fn change_title(change: &CatalogueChange) -> String {
    match change {
        CatalogueChange::Brick { id, .. } => tr!("Brique {id}", "Brick {id}"),
        CatalogueChange::Skill { name, .. } => format!("Skill {name}"),
        CatalogueChange::Subagent { name, .. } => tr!("Sous-agent {name}", "Subagent {name}"),
        CatalogueChange::Disable { id } => tr!("Désactiver la brique {id}", "Disable brick {id}"),
        CatalogueChange::Enable { id } => tr!("Réactiver la brique {id}", "Re-enable brick {id}"),
    }
}

/// The files the change writes, by path, so the master reads what they validate.
fn change_files(change: &CatalogueChange) -> Vec<(String, &str)> {
    match change {
        CatalogueChange::Brick { id, content } => vec![(format!("bricks/{id}.yml"), content)],
        CatalogueChange::Skill { name, files } => files
            .iter()
            .map(|(path, content)| (format!("skills/{name}/{path}"), content.as_str()))
            .collect(),
        CatalogueChange::Subagent { name, content } => vec![(format!("subagents/{name}.md"), content)],
        CatalogueChange::Disable { .. } | CatalogueChange::Enable { .. } => Vec::new(),
    }
}

fn file_view(
    message_id: &str,
    path: String,
    content: &str,
    is_open: bool,
    thread: &WeakEntity<Thread>,
    palette: &Palette,
) -> AnyElement {
    let key = format!("{message_id}:{path}");
    let (thread, toggled, hover) = (thread.clone(), key.clone(), palette.card_foot);
    let chevron = if is_open {
        icons::CHEVRON_DOWN
    } else {
        icons::CHEVRON_RIGHT
    };
    div()
        .border_t_1()
        .border_color(palette.line)
        .child(
            div()
                .id(SharedString::from(format!("file:{key}")))
                .flex()
                .items_center()
                .gap_2()
                .m_1()
                .rounded(ROW_RADIUS)
                .px_2()
                .py_1()
                .font_family(MONO_FONT)
                .text_size(px(11.5))
                .line_height(px(18.0))
                .text_color(palette.muted_foreground)
                .cursor_pointer()
                .keyboard_stop(palette)
                .hover(move |style| style.bg(hover))
                .on_click(move |_, _, cx| {
                    let _ = thread.update(cx, |thread, cx| thread.toggle_file(&toggled, cx));
                })
                .child(icon(chevron, 12.0))
                .child(div().min_w_0().child(path)),
        )
        .when(is_open, |file| {
            file.child(
                div()
                    .id(SharedString::from(format!("content:{key}")))
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .border_t_1()
                    .border_color(palette.line)
                    .bg(palette.card_foot)
                    .px_3()
                    .py_2()
                    .font_family(MONO_FONT)
                    .text_size(text::SMALL)
                    .line_height(px(18.0))
                    .child(content.to_owned()),
            )
        })
        .into_any_element()
}

/// A change to the catalogue the orchestrator proposes. Nothing is written before the master
/// validates; the daemon keeps the decision on the message.
fn catalogue_card(
    message: &ChatMessage,
    change: &CatalogueChange,
    decision: Option<CatalogueDecision>,
    is_file_open: &dyn Fn(&str) -> bool,
    thread: &WeakEntity<Thread>,
    store: &Entity<Store>,
    cx: &App,
) -> Card {
    let palette = &Palette::of(cx);
    let key = format!("catalogue:{}", message.id);
    let call = store.read(cx).call(&key);
    let reason = message
        .card
        .as_ref()
        .and_then(|card| card.detail.clone())
        .unwrap_or_else(|| message.text.clone());
    let (icon, tone, state) = match decision {
        None => (icons::CATALOGUE, Tone::Working, "Catalogue".to_owned()),
        Some(CatalogueDecision::Applied) => (
            icons::CHECK,
            Tone::Success,
            tr!("Catalogue appliqué", "Catalogue applied"),
        ),
        Some(CatalogueDecision::Refused) => (
            icons::CATALOGUE,
            Tone::Neutral,
            tr!("Catalogue refusé", "Catalogue refused"),
        ),
    };
    let decide = |label: String, look: ButtonVariant, wanted: CatalogueDecision, name: &str| {
        let (handle, call_key, message_id) = (store.clone(), key.clone(), message.id.clone());
        // Done too: the message is about to come back with the decision.
        let is_disabled = matches!(call, Some(Call::Pending | Call::Done));
        let id = SharedString::from(format!("{name}:{}", message.id));
        button(id, label, look, is_disabled, move |_, _, cx| {
            let message_id = message_id.clone();
            handle.update(cx, |store, cx| {
                store.act(call_key.clone(), cx, move |client| {
                    client.decide_catalogue_change(&message_id, wanted)
                });
            });
        })
        .into_any_element()
    };
    let footer = if decision.is_some() {
        Vec::new()
    } else {
        let unreachable = tr!("Atlas est injoignable, réessayez.", "Atlas is unreachable, try again.");
        let failure = store.read(cx).failure(&key, unreachable);
        vec![
            div()
                .mr_auto()
                .min_w_0()
                .text_size(px(11.5))
                .line_height(px(16.0))
                .text_color(palette.blocked_text)
                .children(failure)
                .into_any_element(),
            decide(
                tr!("Refuser", "Refuse"),
                ButtonVariant::Ghost,
                CatalogueDecision::Refused,
                "refuse",
            ),
            decide(
                tr!("Valider", "Approve"),
                ButtonVariant::Primary,
                CatalogueDecision::Applied,
                "approve",
            ),
        ]
    };
    Card {
        icon,
        tone,
        state,
        ticket_ref: None,
        agent_id: None,
        body: vec![card_title(change_title(change)), card_text(reason, palette)],
        rows: change_files(change)
            .into_iter()
            .map(|(path, content)| {
                let is_open = is_file_open(&format!("{}:{path}", message.id));
                file_view(&message.id, path, content, is_open, thread, palette)
            })
            .collect(),
        footer,
    }
}

/// Whether the orchestrator only says something: no card, nothing to do.
pub fn is_plain_text(message: &ChatMessage) -> bool {
    message.kind == MessageKind::Text && message.actions.is_empty()
}

/// The card of a message that is more than words.
pub fn chat_card(
    message: &ChatMessage,
    is_file_open: &dyn Fn(&str) -> bool,
    thread: &WeakEntity<Thread>,
    store: &Entity<Store>,
    cx: &App,
) -> AnyElement {
    let palette = Palette::of(cx);
    // By its action rather than its kind, so a change proposed before the kind existed gets the same card.
    let proposal = message.actions.iter().find_map(|action| match action {
        MessageAction::ApplyCatalogueChange { change, decision } => Some((change, *decision)),
        _ => None,
    });
    let card = if let Some((change, decision)) = proposal {
        catalogue_card(message, change, decision, is_file_open, thread, store, cx)
    } else if message.kind == MessageKind::MergeRequest && message.card.is_some() {
        let found = store.read(cx);
        let agent = message.agent_id.as_deref().and_then(|id| found.factory.agent(id));
        merge_requests_card(message, agent.map(AsRef::as_ref), found, &palette)
    } else {
        plain_card(message, store, &palette, cx)
    };
    card.render(&message.id, store, &palette)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn message(kind: &str, card: &Value) -> ChatMessage {
        serde_json::from_value(
            json!({ "id": "m", "role": "assistant", "kind": kind, "text": "said", "card": card,
            "actions": [], "agentId": null, "channelId": null, "cardId": null, "suggestions": [], "createdAt": "2026-01-01T00:00:00Z" }),
        )
        .expect("a message")
    }

    #[test]
    fn a_delivery_with_a_reservation_says_what_is_missing() {
        let _english = atlas_i18n::scoped(atlas_i18n::Language::En);
        let urls = ["https://example.com/1", "https://example.com/2"];
        let plain = message(
            "delivered",
            &json!({ "ticketRef": null, "steps": [], "mergeRequests": urls }),
        );
        let reserved = message(
            "delivered",
            &json!({ "ticketRef": null, "steps": [], "mergeRequests": [], "detail": "a test fails" }),
        );
        let said = copy(plain.kind, &plain, None);
        assert_eq!(
            (said.title.as_deref(), said.text),
            (Some("The MRs wait for your review"), None)
        );
        let said = copy(reserved.kind, &reserved, None);
        assert_eq!(said.title.as_deref(), Some("The work is done"));
        assert_eq!(said.text.as_deref(), Some("But a test fails."));
    }

    #[test]
    fn a_note_without_its_action_shows_the_message() {
        let note = message("note", &Value::Null);
        assert!(copy(note.kind, &note, None).has_message);
        let (repo, text) = (Some("shop".to_owned()), "use pnpm".to_owned());
        assert_eq!(copy(note.kind, &note, Some((&repo, &text))).quote, Some(text.clone()));
    }
}
