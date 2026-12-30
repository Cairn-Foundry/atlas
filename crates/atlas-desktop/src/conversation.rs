// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One thread on the sheet: its header and menu, what calls for the master, its messages, and where he writes.

use std::collections::HashSet;
use std::sync::Arc;

use adret::components::text_input::{InputEvent, TextInput};
use adret::icon::{Icon, IconName};
use atlas_i18n::tr;
use atlas_link::routes;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement, Render, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use serde_json::json;

use crate::channel_text;
use crate::composer::Composer;
use crate::factory::{Factory, ThreadKey};
use crate::format;
use crate::merge_requests;
use crate::model::{
    AgentStatus, AgentView, CardAnswer, CardKind, CardState, ChannelDeletionView, ChannelView, DecisionView,
    OnboardingStep, PlannedLaunchView, StepState,
};
use crate::navigation::main_mark;
use crate::recap::{merge_request_line, pass_label};
use crate::references::{self, Reference};
use crate::store::{ChannelAct, Store};
use crate::theme::{Palette, text};
use crate::thread::{COLUMN_WIDTH, Thread, Withdraw};
use crate::thread_card::{
    agent_dot, agent_state, answer_key, progress_row, progress_text, step_bar, step_mark, step_note,
};
use crate::ui::{
    Pill, bare_pill, call_pill, disc, drag_area, link, menu, menu_row, panel_card, panel_line, pill, pressable,
    recap_row, round_button, scrolling, side_panel, skeleton, tip_about,
};
use crate::welcome;
use crate::workflow::{active_ms, elapsed_label, weighted_tokens};

/// Replies offered at once.
const MAX_SUGGESTIONS: usize = 3;
/// Agents whose progress is shown above the field: the others are one click away.
const MAX_PROGRESS: usize = 2;

/// What stands between the header and the messages until the master closes it.
enum Notice {
    /// Asks before a channel is deleted for good.
    Delete {
        dependents: Vec<String>,
    },
    Refused(String),
    /// Asks before the main thread starts afresh.
    Reset,
}

pub struct ConversationView {
    store: Entity<Store>,
    key: ThreadKey,
    thread: Entity<Thread>,
    composer: Entity<Composer>,
    notice: Option<Notice>,
    /// The new name being typed.
    renaming: Option<Entity<TextInput>>,
    /// The decision being corrected, and what is typed about it.
    correcting: Option<(String, Entity<TextInput>)>,
    is_menu_open: bool,
    menu_focus: FocusHandle,
    panel: Option<Panel>,
    /// The agents of the workflow panel whose details are shown, by their id.
    detailed: HashSet<String>,
}

/// What is shown beside the messages of a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Workflow,
    References,
}

/// The replies offered above the field: those of the card that waits, else those of the last message.
fn suggestions(factory: &Factory, key: &ThreadKey) -> Vec<String> {
    if key.is_none() && factory.onboarding != OnboardingStep::Done {
        return welcome::suggestions(factory.onboarding);
    }
    let Some(last) = factory.thread(key).and_then(|thread| thread.messages.last()) else {
        return Vec::new();
    };
    let card = last.card_id.as_ref().and_then(|id| factory.cards.get(id));
    let offered = match card {
        Some(card) if card.state == CardState::Open => &card.content.suggestions,
        Some(_) => return Vec::new(),
        None => &last.suggestions,
    };
    offered.iter().take(MAX_SUGGESTIONS).cloned().collect()
}

/// Rows of a panel that go together, under their title.
fn panel_group(title: String, rows: Vec<Div>, palette: &Palette) -> Div {
    panel_card(palette)
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
        .children(rows)
}

/// What an agent whose work is over leaves behind: its merge requests, else the end of its work.
fn outcome(agent: &AgentView) -> String {
    let requests = agent.merge_requests.iter().map(|request| {
        let state = request.state.map(merge_requests::state_label);
        let parts = [Some(merge_requests::reference(request)), state];
        parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
    });
    let requests: Vec<_> = requests.collect();
    if requests.is_empty() {
        tr!("Travail terminé", "Work done")
    } else {
        requests.join(" ; ")
    }
}

impl ConversationView {
    pub fn new(store: Entity<Store>, key: ThreadKey, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let thread = cx.new(|cx| Thread::new(store.clone(), key.clone(), cx));
        let composer = cx.new(|cx| Composer::new(store.clone(), key.clone(), window, cx));
        cx.subscribe_in(&thread, window, |this, _, withdraw: &Withdraw, window, cx| {
            this.withdraw(withdraw, window, cx);
        })
        .detach();
        Self {
            store,
            key,
            thread,
            composer,
            notice: None,
            renaming: None,
            correcting: None,
            is_menu_open: false,
            menu_focus: cx.focus_handle(),
            panel: None,
            detailed: HashSet::new(),
        }
    }

    /// Does what the menu of the list asked for this channel.
    fn take_wanted_act(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.store.read(cx).wanted_act.as_ref();
        if wanted.is_none_or(|(id, _)| self.key.as_ref() != Some(id)) {
            return;
        }
        match self.store.update(cx, |store, _| store.wanted_act.take()) {
            Some((_, ChannelAct::Rename)) => self.start_renaming(window, cx),
            Some((_, ChannelAct::Delete)) => self.ask_deletion(cx),
            None => {}
        }
    }

    /// Writes in the field what another view asked to talk about here.
    fn take_wanted_words(&self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.store.read(cx).wanted_words.as_ref();
        if wanted.is_none_or(|(id, _)| self.key.as_ref() != Some(id)) {
            return;
        }
        if let Some((_, words)) = self.store.update(cx, |store, _| store.wanted_words.take()) {
            self.composer
                .update(cx, |composer, cx| composer.quote(&words, window, cx));
        }
    }

    /// Whether leaving this thread loses nothing the master was doing there.
    pub fn is_untouched(&self, cx: &App) -> bool {
        self.renaming.is_none() && self.composer.read(cx).is_untouched(cx)
    }

    fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.panel = (self.panel != Some(panel)).then_some(panel);
        cx.notify();
    }

    fn channel<'a>(&self, cx: &'a Context<Self>) -> Option<&'a Arc<ChannelView>> {
        self.store.read(cx).factory.channel(self.key.as_ref()?)
    }

    fn withdraw(&self, Withdraw(message): &Withdraw, window: &mut Window, cx: &mut Context<Self>) {
        let path = routes::path(routes::MESSAGE_WITHDRAW, &[&message.id]);
        let answer = self.store.read(cx).request(cx, move |client| client.post(&path, None));
        let (composer, text) = (self.composer.clone(), message.text.clone());
        cx.spawn_in(window, async move |_, cx| {
            // Refused when it was just taken up: it is no longer waiting, and its row says so.
            if answer.await.is_ok() {
                let _ = composer.update_in(cx, |composer, window, cx| composer.recall(&text, window, cx));
            }
        })
        .detach();
    }

    fn post(&self, name: &str, path: String, cx: &mut Context<Self>) {
        let key = format!("{name}:{}", self.key.as_deref().unwrap_or("main"));
        self.store.update(cx, |store, cx| {
            store.act(key, cx, move |client| client.post(&path, None));
        });
    }

    fn channel_path(&self, route: &str) -> String {
        routes::path(route, &[self.key.as_deref().unwrap_or_default()])
    }

    fn start_renaming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.channel(cx).map(|channel| channel.title.clone()) else {
            return;
        };
        let field = cx.new(|cx| {
            TextInput::new(tr!("Nom du channel", "Name of the channel"), cx)
                .value(title)
                .submit_on_enter()
        });
        cx.subscribe(&field, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submitted) {
                this.rename(cx);
            }
        })
        .detach();
        field.update(cx, TextInput::select_all);
        field.focus_handle(cx).focus(window, cx);
        self.renaming = Some(field);
        cx.notify();
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.renaming.take() else { return };
        let title = field.read(cx).text().trim().to_owned();
        if !title.is_empty() {
            let path = self.channel_path(routes::CHANNEL_TITLE);
            self.store.update(cx, |store, cx| {
                store.keep_channel(&self.key);
                store.act("rename", cx, move |client| {
                    client.post(&path, Some(&json!({ "title": title })))
                });
            });
        }
        cx.notify();
    }

    /// Asks the daemon what deleting would take away, then the master.
    fn ask_deletion(&mut self, cx: &mut Context<Self>) {
        let path = self.channel_path(routes::CHANNEL_DELETION);
        let answer = self
            .store
            .read(cx)
            .request(cx, move |client| client.get::<ChannelDeletionView>(&path));
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.notice = Some(match answer {
                    Ok(ChannelDeletionView {
                        refusal: Some(reason), ..
                    }) => Notice::Refused(reason),
                    Ok(deletion) => Notice::Delete {
                        dependents: deletion.dependents,
                    },
                    Err(error) => Notice::Refused(error.message_or(tr!(
                        "La suppression n'a pas pu être préparée.",
                        "The deletion could not be prepared."
                    ))),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        let path = self.channel_path(routes::CHANNEL);
        self.store.update(cx, |store, cx| {
            store.act("delete-channel", cx, move |client| client.delete(&path));
        });
        cx.notify();
    }

    fn menu(&self, palette: &Palette, cx: &Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        let mut row = |id, name, label: String, color, act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            rows.push(menu_row(
                id,
                name,
                label,
                color,
                palette,
                cx.listener(move |this, _, window, cx| {
                    this.is_menu_open = false;
                    act(this, window, cx);
                    cx.notify();
                }),
            ));
        };
        let strong = palette.foreground;
        if let Some(channel) = self.channel(cx) {
            row(
                "rename",
                IconName::Edit,
                tr!("Renommer", "Rename"),
                strong,
                Self::start_renaming,
            );
            if channel.archived_at.is_some() {
                row(
                    "reopen",
                    IconName::Refresh,
                    tr!("Rouvrir", "Reopen"),
                    strong,
                    |this, _, cx| {
                        this.post("reopen", this.channel_path(routes::CHANNEL_REOPEN), cx);
                    },
                );
            } else {
                row(
                    "archive",
                    IconName::Folder,
                    tr!("Archiver", "Archive"),
                    strong,
                    |this, _, cx| {
                        this.post("archive", this.channel_path(routes::CHANNEL_ARCHIVE), cx);
                    },
                );
            }
            row(
                "delete",
                IconName::Trash,
                tr!("Supprimer", "Delete"),
                palette.blocked_text,
                |this, _, cx| this.ask_deletion(cx),
            );
        } else {
            row(
                "broadcast",
                IconName::Chat,
                tr!("Écrire à tous les agents", "Write to all agents"),
                strong,
                |this, _, cx| {
                    this.composer
                        .update(cx, |composer, cx| composer.set_broadcast(true, cx))
                },
            );
            row(
                "reset",
                IconName::Refresh,
                tr!("Repartir d'un fil neuf", "Start a fresh thread"),
                strong,
                |this, _, _| this.notice = Some(Notice::Reset),
            );
        }
        let close = |this: &mut Self, _: &mut Context<Self>| this.is_menu_open = false;
        menu(&self.menu_focus, palette, cx, close, rows)
    }

    fn agents(&self, cx: &Context<Self>) -> (Vec<Arc<AgentView>>, Vec<Arc<AgentView>>) {
        self.key
            .as_ref()
            .map_or_else(Default::default, |id| self.store.read(cx).factory.channel_agents(id))
    }

    /// Whether the workflow panel has something to tell: agents, planned work or decisions.
    fn has_workflow(&self, cx: &Context<Self>) -> bool {
        let (live, archived) = self.agents(cx);
        let thread = self.store.read(cx).factory.thread(&self.key);
        !live.is_empty()
            || !archived.is_empty()
            || thread.is_some_and(|thread| !thread.launches.is_empty() || !thread.decisions.is_empty())
    }

    fn header(&self, palette: &Palette, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let is_onboarding = self.key.is_none() && store.factory.onboarding != OnboardingStep::Done;
        // A channel with a description puts it under its name, and where it stands beside.
        let mut beside = None;
        let (mark, title, note) = if let Some(channel) = self.channel(cx) {
            let about = [
                Some(channel_text::live_state(channel, &store.factory)),
                channel.ticket_ref.clone(),
                channel.project.clone(),
            ];
            let about = about.into_iter().flatten().collect::<Vec<_>>().join(", ");
            let mark = disc(channel_text::icon(channel), 36.0, palette.bubble, palette.foreground);
            let title = if channel_text::is_being_named(channel, &store.factory) {
                String::new()
            } else {
                channel_text::title(channel)
            };
            match channel.summary.clone().filter(|summary| !summary.trim().is_empty()) {
                Some(summary) => {
                    beside = Some(about);
                    (mark, title, summary)
                }
                None => (mark, title, about),
            }
        } else if is_onboarding {
            let note = tr!(
                "Deux minutes pour l'adapter à votre façon de travailler",
                "Two minutes to fit it to the way you work"
            );
            let title = tr!("Bienvenue dans Atlas", "Welcome to Atlas");
            (main_mark(36.0, palette), title, note)
        } else {
            (
                main_mark(36.0, palette),
                channel_text::main_title(),
                channel_text::main_note(&store.factory),
            )
        };
        let (live, _) = self.agents(cx);
        let count = live.iter().filter(|agent| agent.status != AgentStatus::Done).count();
        let workflow = self.has_workflow(cx).then(|| {
            let count = match count {
                0 => None,
                1 => Some("1 agent".to_owned()),
                count => Some(format!("{count} agents")),
            };
            bare_pill(
                "workflow",
                "Workflow",
                Pill::Quiet,
                false,
                palette,
                cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Workflow, cx)),
            )
            .child(Icon::new(IconName::Roadmap))
            .child("Workflow")
            .children(count.map(|count| {
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.subtle)
                    .child(count)
            }))
        });
        let found: usize = self.references(cx).iter().map(|(_, rows)| rows.len()).sum();
        let references = (found > 0).then(|| {
            let label = tr!("Références", "References");
            bare_pill(
                "references",
                label.clone(),
                Pill::Quiet,
                false,
                palette,
                cx.listener(|this, _, _, cx| this.toggle_panel(Panel::References, cx)),
            )
            .child(Icon::new(IconName::Link))
            .child(label)
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.subtle)
                    .child(found.to_string()),
            )
        });
        let more = if is_onboarding {
            let store = self.store.clone();
            pill(
                "skip-onboarding",
                tr!("Passer", "Skip"),
                Pill::Quiet,
                false,
                palette,
                move |_, _, cx| {
                    store.update(cx, |store, cx| store.set_onboarding(OnboardingStep::Done, cx));
                },
            )
            .into_any_element()
        } else {
            let button = round_button(
                "more",
                IconName::More,
                tr!("Autres actions", "More actions"),
                36.0,
                palette,
                cx.listener(|this, _, window, cx| {
                    this.is_menu_open = !this.is_menu_open;
                    if this.is_menu_open {
                        this.menu_focus.focus(window, cx);
                    }
                    cx.notify();
                }),
            );
            div()
                .relative()
                .child(button)
                .children(self.is_menu_open.then(|| self.menu(palette, cx)))
                .into_any_element()
        };
        let name = if let Some(field) = &self.renaming {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(280.0)).child(field.clone()))
                .child(pill(
                    "save-name",
                    tr!("Enregistrer", "Save"),
                    Pill::Accent,
                    false,
                    palette,
                    cx.listener(|this, _, _, cx| this.rename(cx)),
                ))
                .child(pill(
                    "keep-name",
                    tr!("Annuler", "Cancel"),
                    Pill::Quiet,
                    false,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.renaming = None;
                        cx.notify();
                    }),
                ))
        } else {
            let label = title.clone();
            let name = if title.is_empty() {
                skeleton(px(180.0), 14.0, palette)
            } else {
                div()
                    .truncate()
                    .text_size(text::HEADING)
                    .line_height(px(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title)
                    .into_any_element()
            };
            let is_described = beside.is_some();
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .h(px(20.0))
                        .min_w_0()
                        .items_center()
                        .gap_2()
                        .child(name)
                        .children(beside.map(|about| {
                            div()
                                .flex_none()
                                .text_size(text::LABEL)
                                .text_color(palette.subtle)
                                .child(about)
                        })),
                )
                .child(
                    div()
                        .id("conversation-note")
                        .truncate()
                        .text_size(text::LABEL)
                        .line_height(px(17.0))
                        .text_color(palette.muted_foreground)
                        // The header cuts it short: it is read whole under the pointer.
                        .when(is_described, |line| line.tooltip(tip_about(label, note.clone())))
                        .child(note),
                )
        };
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .pt(px(14.0))
            .pb(px(14.0))
            .pl_6()
            .pr_5()
            .border_b_1()
            .border_color(palette.line)
            .child(mark)
            .child(name.flex_1())
            .children(references)
            .children(workflow)
            .child(more);
        drag_area(bar, "conversation-header", window, cx)
    }

    /// A band that says something and what to do about it.
    fn band(&self, fill: gpui_kit::Hsla, text: String, actions: Vec<AnyElement>) -> Div {
        div().flex_none().px_8().pt_4().pb_2().child(
            div()
                .mx_auto()
                .w_full()
                .max_w(px(COLUMN_WIDTH))
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(28.0))
                .bg(fill)
                .py(px(10.0))
                .pl_5()
                .pr(px(10.0))
                .text_size(text::BODY)
                .line_height(px(20.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py_2()
                        .font_weight(FontWeight::MEDIUM)
                        .child(text),
                )
                .children(actions),
        )
    }

    fn notice(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let dismiss = |label: String| {
            pill(
                "dismiss",
                label,
                Pill::Quiet,
                false,
                palette,
                cx.listener(|this, _, _, cx| {
                    this.notice = None;
                    cx.notify();
                }),
            )
            .into_any_element()
        };
        let cancel = tr!("Annuler", "Cancel");
        Some(match self.notice.as_ref()? {
            Notice::Refused(reason) => self.band(
                palette.waiting_wash,
                reason.clone(),
                vec![dismiss(tr!("Compris", "Got it"))],
            ),
            Notice::Delete { dependents } => {
                let ask = tr!(
                    "Supprimer ce channel et ses messages ? Rien ne permettra de les retrouver.",
                    "Delete this channel and its messages? Nothing will bring them back."
                );
                let text = if dependents.is_empty() {
                    ask
                } else {
                    let names = dependents.join(", ");
                    tr!(
                        "{ask} Des travaux programmés l'attendent : {names}.",
                        "{ask} Planned work waits for it: {names}."
                    )
                };
                let delete = pill(
                    "confirm-delete",
                    tr!("Supprimer", "Delete"),
                    Pill::Danger,
                    false,
                    palette,
                    cx.listener(|this, _, _, cx| this.delete(cx)),
                );
                self.band(
                    palette.waiting_wash,
                    text,
                    vec![dismiss(cancel), delete.into_any_element()],
                )
            }
            Notice::Reset => {
                let text = tr!(
                    "Effacer les messages du fil principal et repartir de zéro ? Vos channels restent.",
                    "Erase the messages of the main thread and start over? Your channels stay."
                );
                let reset = pill(
                    "confirm-reset",
                    tr!("Repartir de zéro", "Start over"),
                    Pill::Danger,
                    false,
                    palette,
                    cx.listener(|this, _, _, cx| {
                        this.notice = None;
                        this.post("reset", routes::ORCHESTRATOR_RESET.to_owned(), cx);
                    }),
                );
                self.band(
                    palette.waiting_wash,
                    text,
                    vec![dismiss(cancel), reset.into_any_element()],
                )
            }
        })
    }

    /// Why the last call of the menu failed, or why the thread cannot be read.
    fn failure(&self, cx: &Context<Self>) -> Option<String> {
        let store = self.store.read(cx);
        let name = self.key.as_deref().unwrap_or("main");
        let fallback = || tr!("L'action n'a pas abouti.", "The action did not go through.");
        ["archive", "reopen", "reset"]
            .iter()
            .find_map(|verb| store.failure(&format!("{verb}:{name}"), fallback()))
            .or_else(|| store.failure("rename", fallback()))
            .or_else(|| store.failure("delete-channel", fallback()))
            .or_else(|| store.failure("correct", fallback()))
            .or_else(|| store.thread_failure.clone())
    }

    /// The archive the channel is in, or the plan it waits for: its card may be out of sight.
    fn banner(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let channel = self.channel(cx)?;
        let store = self.store.read(cx);
        if let Some(plan) = store
            .factory
            .open_cards(&channel.id)
            .find(|card| card.kind == CardKind::Plan)
        {
            let card_id = plan.id.clone();
            let show = pill(
                "show-plan",
                tr!("Voir le plan", "See the plan"),
                Pill::Accent,
                false,
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.thread.update(cx, |thread, cx| thread.show_card(&card_id, cx));
                }),
            );
            let text = tr!("Un dossier attend votre décision", "A plan waits for your decision");
            return Some(self.band(palette.waiting_wash, text, vec![show.into_any_element()]));
        }
        let at = format::message_time(channel.archived_at.as_ref()?, store.now);
        let key = format!("reopen:{}", channel.id);
        let reopen = call_pill(
            &key,
            tr!("Rouvrir", "Reopen"),
            Pill::Accent,
            store,
            palette,
            cx.listener(|this, _, _, cx| this.post("reopen", this.channel_path(routes::CHANNEL_REOPEN), cx)),
        );
        let text = tr!("Channel archivé, {at}", "Channel archived, {at}");
        Some(self.band(palette.bubble, text, vec![reopen.into_any_element()]))
    }

    /// The agents at work in the channel, always in sight above the field. The workflow panel says the
    /// same in full: one of them is shown at a time.
    fn progress(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        if self.panel == Some(Panel::Workflow) {
            return None;
        }
        let (live, _) = self.agents(cx);
        let mut at_work: Vec<_> = live.iter().filter(|agent| agent.status != AgentStatus::Done).collect();
        // Those that wait for the master are never the ones left out.
        at_work.sort_by_key(|agent| agent.status == AgentStatus::Working);
        let hidden = at_work.len().saturating_sub(MAX_PROGRESS);
        let others = (hidden > 0).then(|| {
            let label = if hidden == 1 {
                tr!("1 autre agent", "1 more agent")
            } else {
                tr!("{hidden} autres agents", "{hidden} more agents")
            };
            div().flex().text_size(text::LABEL).child(
                link("more-progress".to_owned(), label, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Panel::Workflow, cx))),
            )
        });
        let rows = at_work
            .iter()
            .take(MAX_PROGRESS)
            .map(|agent| progress_row(agent, &self.store, palette, cx));
        (!at_work.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .rounded(px(20.0))
                .bg(palette.bubble)
                .px_4()
                .py_3()
                .children(rows)
                .children(others)
        })
    }

    fn references(&self, cx: &Context<Self>) -> Vec<(String, Vec<Reference>)> {
        self.key
            .as_ref()
            .map_or_else(Vec::new, |id| references::references(&self.store.read(cx).factory, id))
    }

    fn suggestion_pills(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        let offered = suggestions(&self.store.read(cx).factory, &self.key);
        if offered.is_empty() || self.store.read(cx).factory.is_busy(&self.key) {
            return None;
        }
        let pills = offered.into_iter().enumerate().map(|(index, text)| {
            pill(
                SharedString::from(format!("suggestion:{index}")),
                text.clone(),
                Pill::Outline,
                false,
                palette,
                cx.listener(move |this, _, window, cx| this.reply(&text, window, cx)),
            )
        });
        Some(div().flex().flex_wrap().gap_2().children(pills))
    }

    /// An offered reply answers the card that waits, else it is said in the thread.
    fn reply(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let factory = &self.store.read(cx).factory;
        let card_id = factory
            .thread(&self.key)
            .and_then(|thread| thread.messages.last()?.card_id.clone())
            .filter(|id| {
                factory
                    .cards
                    .get(id)
                    .is_some_and(|card| card.state == CardState::Open && card.kind != CardKind::Setting)
            });
        let Some(card_id) = card_id else {
            self.composer
                .update(cx, |composer, cx| composer.send_text(text, window, cx));
            return;
        };
        let answer = CardAnswer::Reply { text: text.to_owned() };
        self.store.update(cx, |store, cx| {
            store.act(answer_key(&card_id), cx, move |client| {
                client.answer_card(&card_id, &answer)
            });
        });
    }

    /// Opens the session of an agent, or nothing once it is archived.
    fn session_link(&self, agent: &AgentView, palette: &Palette, cx: &Context<Self>) -> Option<Stateful<Div>> {
        self.store.read(cx).factory.agent(&agent.id)?;
        let (store, agent_id) = (self.store.clone(), agent.id.clone());
        let id = format!("panel-session:{}", agent.id);
        Some(
            link(id, tr!("Voir la session", "See the session"), palette)
                .on_click(move |_, _, cx| store.update(cx, |store, cx| store.open_agent(&agent_id, cx))),
        )
    }

    fn toggle_details(&mut self, agent_id: &str, cx: &mut Context<Self>) {
        if !self.detailed.remove(agent_id) {
            self.detailed.insert(agent_id.to_owned());
        }
        cx.notify();
    }

    /// An agent whose work is not over: its name, where it stands, and the rest on demand.
    fn agent_card(&self, agent: &Arc<AgentView>, palette: &Palette, cx: &Context<Self>) -> Div {
        let elapsed = elapsed_label(agent, self.store.read(cx).now);
        let is_detailed = self.detailed.contains(&agent.id);
        let agent_id = agent.id.clone();
        let label = if is_detailed {
            tr!("Masquer", "Hide")
        } else {
            tr!("Détails", "Details")
        };
        let details = link(format!("details:{}", agent.id), label, palette)
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.muted_foreground)
            .aria_expanded(is_detailed)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_details(&agent_id, cx)));
        panel_card(palette)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(agent.title.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(text::LABEL)
                            .line_height(px(18.0))
                            .text_color(palette.muted_foreground)
                            .child(agent_dot(agent.status, palette))
                            .children(agent_state(agent.status, palette))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(progress_text(agent, elapsed.as_deref())),
                            ),
                    ),
            )
            .child(step_bar(agent, palette))
            .children(
                agent
                    .merge_requests
                    .iter()
                    .map(|request| merge_request_line(request, &self.store, palette)),
            )
            .children(is_detailed.then(|| Self::agent_details(agent, elapsed.as_deref(), palette)))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(text::LABEL)
                    .children(self.session_link(agent, palette, cx))
                    .child(details),
            )
    }

    /// An agent whose work is over, in one line that opens on the rest.
    fn finished_agent(&self, agent: &Arc<AgentView>, palette: &Palette, cx: &Context<Self>) -> Div {
        let is_detailed = self.detailed.contains(&agent.id);
        let agent_id = agent.id.clone();
        let chevron = if is_detailed {
            IconName::CaretDown
        } else {
            IconName::CaretRight
        };
        let row = div()
            .flex()
            .items_center()
            .gap_3()
            .child(Icon::new(IconName::Check).color(palette.muted_foreground))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(agent.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SMALL)
                            .line_height(px(16.0))
                            .text_color(palette.muted_foreground)
                            .child(outcome(agent)),
                    ),
            )
            .child(Icon::new(chevron).color(palette.muted_foreground));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                pressable(row, format!("finished:{}", agent.id), palette)
                    .aria_label(agent.title.clone())
                    .aria_expanded(is_detailed)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_details(&agent_id, cx))),
            )
            .when(is_detailed, |column| {
                column
                    .children(
                        agent
                            .merge_requests
                            .iter()
                            .map(|request| merge_request_line(request, &self.store, palette)),
                    )
                    .child(Self::agent_details(agent, None, palette))
                    .children(
                        self.session_link(agent, palette, cx)
                            .map(|session| div().flex().text_size(text::LABEL).child(session)),
                    )
            })
    }

    /// The steps of an agent, one line each, then its branch and what it took so far.
    fn agent_details(agent: &AgentView, elapsed: Option<&str>, palette: &Palette) -> Div {
        let steps = agent.steps.iter().map(|step| {
            let name = match pass_label(step.pass) {
                Some(pass) => format!("{}, {pass}", step.name),
                None => step.name.clone(),
            };
            let name = div()
                .when(step.state == StepState::Upcoming, |name| {
                    name.text_color(palette.muted_foreground)
                })
                .child(name);
            let took = match step.state {
                StepState::Current => elapsed.map(str::to_owned),
                StepState::Done => active_ms(step).map(format::duration),
                StepState::Upcoming => None,
                StepState::Skipped | StepState::External => Some(step_note(step, None)),
            };
            panel_line(step_mark(step.state, 14.0, palette), name, took, palette)
        });
        let summary = &agent.summary;
        let facts = [
            (tr!("Projet", "Project"), Some(agent.repo_name.clone())),
            (
                tr!("Branche", "Branch"),
                Some(agent.branch.clone()).filter(|branch| !branch.is_empty()),
            ),
            (
                tr!("Durée active", "Active time"),
                summary.active_ms.map(|active| format::duration(active.cast_signed())),
            ),
            (
                "Tokens".to_owned(),
                summary
                    .tokens
                    .as_ref()
                    .map(|tokens| format::tokens(weighted_tokens(tokens))),
            ),
        ];
        let facts = facts
            .into_iter()
            .filter_map(|(term, value)| Some(recap_row(term, value?, palette)));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(text::LABEL)
            .line_height(px(18.0))
            .child(div().flex().flex_col().gap_2().children(steps))
            .child(div().flex().flex_col().gap_1().children(facts))
    }

    fn start_correcting(&mut self, decision_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let label = tr!("Ce que vous préférez", "What you prefer");
        let field = cx.new(|cx| TextInput::new(label.clone(), cx).placeholder(label).submit_on_enter());
        cx.subscribe(&field, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Submitted) {
                this.correct(cx);
            }
        })
        .detach();
        field.focus_handle(cx).focus(window, cx);
        self.correcting = Some((decision_id, field));
        cx.notify();
    }

    fn correct(&mut self, cx: &mut Context<Self>) {
        let Some((id, field)) = self.correcting.take() else {
            return;
        };
        let text = field.read(cx).text().trim().to_owned();
        if !text.is_empty() {
            let path = routes::path(routes::DECISION_CORRECT, &[&id]);
            self.store.update(cx, |store, cx| {
                store.act("correct", cx, move |client| {
                    client.post(&path, Some(&json!({ "text": text })))
                });
            });
        }
        cx.notify();
    }

    fn decision(&self, decision: &DecisionView, palette: &Palette, cx: &Context<Self>) -> Div {
        let field = self
            .correcting
            .as_ref()
            .filter(|(id, _)| *id == decision.id)
            .map(|(_, field)| field.clone());
        let id = decision.id.clone();
        let correct = (field.is_none() && decision.correction.is_none()).then(|| {
            div().flex().text_size(text::LABEL).child(
                link(format!("correct:{id}"), tr!("Corriger", "Correct"), palette).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.start_correcting(id.clone(), window, cx);
                    },
                )),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("{} : {}", decision.subject, decision.choice)),
            )
            .children(decision.reason.clone().map(|reason| {
                div()
                    .text_size(text::SMALL)
                    .line_height(px(16.0))
                    .text_color(palette.muted_foreground)
                    .child(reason)
            }))
            .children(decision.correction.clone().map(|correction| {
                div()
                    .text_size(text::SMALL)
                    .line_height(px(16.0))
                    .text_color(palette.accent_text)
                    .child(tr!("Corrigé : {correction}", "Corrected: {correction}"))
            }))
            .children(field)
            .children(correct)
    }

    fn launch(&self, launch: &PlannedLaunchView, palette: &Palette) -> Div {
        let waits = launch
            .conditions
            .iter()
            .map(channel_text::condition)
            .collect::<Vec<_>>()
            .join(", ");
        let act = |verb: &'static str, route: &str, label: String| {
            let path = routes::path(route, &[&launch.id]);
            let (key, store) = (format!("{verb}:{}", launch.id), self.store.clone());
            link(key.clone(), label, palette).on_click(move |_, _, cx| {
                let path = path.clone();
                store.update(cx, |store, cx| {
                    store.act(key.clone(), cx, move |client| client.post(&path, None));
                });
            })
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().font_weight(FontWeight::MEDIUM).child(launch.title.clone()))
            .child(
                div()
                    .text_size(text::SMALL)
                    .line_height(px(16.0))
                    .text_color(palette.muted_foreground)
                    .child(tr!("Attend {waits}", "Waits for {waits}")),
            )
            .children(launch.problem.clone().map(|problem| {
                div()
                    .text_size(text::SMALL)
                    .text_color(palette.blocked_text)
                    .child(problem)
            }))
            .child(
                div()
                    .flex()
                    .gap_4()
                    .text_size(text::LABEL)
                    .child(act(
                        "start",
                        routes::LAUNCH_START,
                        tr!("Lancer maintenant", "Launch now"),
                    ))
                    .child(act("cancel", routes::LAUNCH_CANCEL, tr!("Annuler", "Cancel"))),
            )
    }

    fn workflow_panel(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let (live, archived) = self.agents(cx);
        let (over, under_way): (Vec<_>, Vec<_>) = live.into_iter().partition(|agent| agent.status == AgentStatus::Done);
        let agents = under_way.iter().map(|agent| self.agent_card(agent, palette, cx));
        let finished: Vec<_> = over
            .iter()
            .chain(archived.iter())
            .map(|agent| self.finished_agent(agent, palette, cx))
            .collect();
        let held = self.store.read(cx).factory.thread(&self.key);
        let group = |title: String, rows: Vec<Div>| (!rows.is_empty()).then(|| panel_group(title, rows, palette));
        let launches = held.map_or_else(Vec::new, |thread| {
            thread
                .launches
                .iter()
                .map(|launch| self.launch(launch, palette))
                .collect()
        });
        let decisions = held.map_or_else(Vec::new, |thread| {
            thread
                .decisions
                .iter()
                .map(|decision| self.decision(decision, palette, cx))
                .collect()
        });
        let content = div()
            .flex()
            .flex_col()
            .gap_3()
            .children(agents)
            .children(group(tr!("Programmé", "Planned"), launches))
            .children(group(tr!("Terminé", "Done"), finished))
            .children(group(tr!("Décidé pour vous", "Decided for you"), decisions));
        self.panel_frame("Workflow".to_owned(), content, palette, cx)
    }

    fn references_panel(&self, palette: &Palette, cx: &Context<Self>) -> Div {
        let groups = self.references(cx).into_iter().map(|(name, found)| {
            let rows = found
                .iter()
                .enumerate()
                .map(|(index, found)| {
                    let id = format!("reference:{name}:{index}");
                    div()
                        .mx(px(-8.0))
                        .child(references::row(id, found, &self.store, palette))
                })
                .collect();
            panel_group(name.clone(), rows, palette).gap_1()
        });
        let content = div().flex().flex_col().gap_3().children(groups);
        self.panel_frame(tr!("Références", "References"), content, palette, cx)
    }

    /// What stands beside the messages, under its title, until the master closes it.
    fn panel_frame(&self, title: String, content: Div, palette: &Palette, cx: &Context<Self>) -> Div {
        let id = SharedString::from(format!("panel:{title}"));
        div().flex_none().h_full().p_3().child(
            side_panel(palette)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .pl_2()
                        .child(
                            div()
                                .text_size(text::PROSE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(round_button(
                            "close-panel",
                            IconName::Close,
                            tr!("Fermer", "Close"),
                            32.0,
                            palette,
                            cx.listener(|this, _, _, cx| {
                                this.panel = None;
                                cx.notify();
                            }),
                        )),
                )
                .child(scrolling(id, div().flex_1().min_h_0()).child(content)),
        )
    }

    fn broadcast_notice(&self, palette: &Palette, cx: &Context<Self>) -> Option<Div> {
        self.composer.read(cx).is_broadcast().then(|| {
            let composer = self.composer.clone();
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(text::LABEL)
                .text_color(palette.subtle)
                .child(Icon::new(IconName::Chat))
                .child(tr!(
                    "Ce message ira à tous les agents.",
                    "This message will go to all agents."
                ))
                .child(
                    link("no-broadcast".to_owned(), tr!("Annuler", "Cancel"), palette).on_click(move |_, _, cx| {
                        composer.update(cx, |composer, cx| composer.set_broadcast(false, cx));
                    }),
                )
        })
    }
}

impl Render for ConversationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = Palette::of(cx);
        self.take_wanted_act(window, cx);
        self.take_wanted_words(window, cx);
        if let Some(id) = self.key.clone().filter(|_| window.is_window_active()) {
            let store = self.store.clone();
            cx.defer(move |cx| store.update(cx, |store, cx| store.see_channel(&id, cx)));
        }
        let header = self.header(&palette, window, cx).into_any_element();
        let failure = self.failure(cx).map(|failure| {
            div()
                .flex_none()
                .px_8()
                .pb_2()
                .text_size(text::LABEL)
                .text_color(palette.blocked_text)
                .child(failure)
        });
        let panel = match self.panel {
            Some(Panel::Workflow) if self.has_workflow(cx) => Some(self.workflow_panel(&palette, cx)),
            Some(Panel::References) => Some(self.references_panel(&palette, cx)),
            _ => None,
        };
        let form = div().flex_none().px_8().pt_1().pb_5().child(
            div()
                .mx_auto()
                .w_full()
                .max_w(px(COLUMN_WIDTH))
                .flex()
                .flex_col()
                .gap_3()
                .children(self.suggestion_pills(&palette, cx))
                .children(self.progress(&palette, cx))
                .children(self.broadcast_notice(&palette, cx))
                .child(self.composer.clone()),
        );
        let column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .children(self.notice(&palette, cx).or_else(|| self.banner(&palette, cx)))
            .children(failure)
            .child(div().flex_1().min_h_0().child(self.thread.clone()))
            .child(form);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(header)
            .child(div().flex().flex_1().min_h_0().child(column).children(panel))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::factory::tests::{empty, event};

    fn message(id: &str, card_id: Value, suggestions: Value) -> Value {
        json!({ "type": "message", "message": { "id": id, "role": "assistant", "kind": "card", "text": "", "card": null,
            "actions": [], "agentId": null, "channelId": null, "cardId": card_id, "suggestions": suggestions,
            "createdAt": "2026-01-01T00:00:00Z" } })
    }

    #[test]
    fn an_answered_card_offers_no_reply() {
        let mut factory = empty();
        factory.apply(event(message("a", Value::Null, json!(["one", "two", "three", "four"]))));
        assert_eq!(suggestions(&factory, &None), ["one", "two", "three"]);
        let card = |state: &str| {
            json!({ "type": "card", "card": { "id": "c", "channelId": null, "agentId": null, "kind": "question",
                "state": state, "content": { "title": "Which?", "body": null, "options": [], "advice": null,
                    "sections": [], "suggestions": ["other"], "command": null, "mergeRequests": [],
                    "launchId": null }, "answer": null } })
        };
        factory.apply(event(card("open")));
        factory.apply(event(message("b", json!("c"), json!([]))));
        assert_eq!(suggestions(&factory, &None), ["other"]);
        factory.apply(event(card("answered")));
        assert!(suggestions(&factory, &None).is_empty());
    }
}
