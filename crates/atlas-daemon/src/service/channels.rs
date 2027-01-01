// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The channels: opening them, naming them, telling where they stand from their agents and their
//! cards, archiving the ones that are over, and deleting one without losing work.

use std::collections::HashSet;
use std::sync::{MutexGuard, PoisonError};

use atlas_link::settings::{MERGED_DAYS, QUIET_DAYS};
use chrono::Duration;
use serde::Deserialize;

use crate::clock::{iso, parse_iso};
use crate::contract::{
    AgentStatus, CardContent, CardKind, CardOption, ChannelDeletionView, ChannelState, ChannelView, CreateChannelInput,
    LaunchCondition, MergeRequestState, MessageAction, MessageKind, MessageRole, MessageTopic, ProjectSummary,
    StepField, ThreadView, UndoTarget, is_unmerged,
};
use crate::error::{Result, refuse};
use crate::language::tr;
use crate::report::says_nothing;
use crate::store::{
    AgentRecord, CONVERTED_KEY, ChannelPatch, ChannelRecord, MergeRequestRecord, MessageExtras, NewCard, NewChannel,
    to_agent_view,
};

use super::{AgentService, Event};

const TITLE_MAX_CHARS: usize = 60;
const SUMMARY_MAX_CHARS: usize = 300;
const PAGE_MESSAGES: usize = 60;

/// Whether an agent left code that is on no target branch yet.
fn has_unmerged_code(agent: &AgentRecord) -> bool {
    // An agent without a branch only reads the merge requests of others.
    if !agent.merge_requests.is_empty() && !agent.branch.is_empty() {
        return agent
            .merge_requests
            .iter()
            .any(|merge_request| is_unmerged(merge_request.state));
    }
    // Without a merge request, only a workflow that delivers one leaves a branch that matters.
    agent.owns_worktree && !agent.branch.is_empty() && agent.steps.iter().any(|step| step.brick_id == "ship")
}

fn is_active(agent: &AgentRecord) -> bool {
    agent.archived_at.is_none() && agent.status != AgentStatus::Done
}

fn clean_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > TITLE_MAX_CHARS || title.contains('\n') {
        refuse!(
            "nom du channel : une ligne de {TITLE_MAX_CHARS} caractères au plus",
            "name of the channel: one line of {TITLE_MAX_CHARS} characters at most"
        );
    }
    Ok(title.to_owned())
}

/// A text on one line, cut at a word so it holds in `most` characters.
pub(super) fn cut_at_word(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= most {
        return text;
    }
    let cut: String = text.chars().take(most - 3).collect();
    let kept = cut.rsplit_once(' ').map_or(cut.as_str(), |(kept, _)| kept);
    format!("{kept}...")
}

/// A title that holds in the list of channels.
pub(super) fn short_title(title: &str) -> String {
    cut_at_word(title, TITLE_MAX_CHARS)
}

/// The name of a channel nobody named yet, in the language of the user.
fn unnamed_title() -> String {
    tr!("Nouveau channel", "New channel")
}

/// Whether a title says nothing yet, in whichever language it was opened.
fn is_unnamed(title: &str) -> bool {
    matches!(title, "Nouveau channel" | "New channel")
}

/// The field of a plan that says what the user gets.
const PLAN_GOAL: &str = "goal";

/// What a session draws from the first words of a channel.
#[derive(Deserialize)]
struct ChannelName {
    #[serde(default)]
    title: String,
    #[serde(default)]
    summary: String,
}

fn parse_channel_name(answer: &str) -> Option<ChannelName> {
    let (start, end) = (answer.find('{')?, answer.rfind('}')?);
    serde_json::from_str(answer.get(start..=end)?).ok()
}

impl AgentService {
    pub fn channel_view(&self, channel: &ChannelRecord) -> Result<ChannelView> {
        let agents = self.store().channel_agents(&channel.id)?;
        let cards = self.store().open_cards()?;
        let waiting: Vec<CardKind> = cards
            .iter()
            .filter(|card| card.channel_id.as_deref() == Some(&channel.id) && card.kind.is_awaiting())
            .map(|card| card.kind)
            .collect();
        let launch = self
            .store()
            .list_launches()?
            .into_iter()
            .find(|launch| launch.view.channel_id == channel.id);
        let on_board = || agents.iter().filter(|agent| agent.archived_at.is_none());
        let merge_requests = || agents.iter().flat_map(|agent| &agent.merge_requests);
        let has = |kinds: &[CardKind]| waiting.iter().any(|kind| kinds.contains(kind));
        let (state, state_detail) = if has(&[CardKind::Question, CardKind::Confirmation, CardKind::Setting])
            || on_board().any(|agent| agent.status == AgentStatus::Waiting && waiting.is_empty())
        {
            (ChannelState::Question, None)
        } else if has(&[CardKind::Plan]) {
            (ChannelState::Plan, None)
        } else if has(&[CardKind::Block]) || on_board().any(|agent| agent.status == AgentStatus::Blocked) {
            (ChannelState::Blocked, None)
        } else if let Some(working) = on_board().find(|agent| agent.status == AgentStatus::Working) {
            let step = working.current_step().map(|step| step.name.clone());
            (ChannelState::Working, step)
        } else if let Some(launch) = launch {
            let waits = launch
                .view
                .conditions
                .first()
                .map(|condition| self.describe_condition(condition));
            (ChannelState::Planned, waits)
        } else if has(&[CardKind::Report]) {
            (ChannelState::Report, None)
        } else if merge_requests().next().is_some()
            && merge_requests().all(|merge_request| merge_request.state == Some(MergeRequestState::Merged))
        {
            (ChannelState::Merged, None)
        } else if on_board().any(|agent| agent.status == AgentStatus::Done) {
            let is_final =
                |merge_request: &MergeRequestRecord| merge_request.state.is_some_and(|state| state.is_final());
            let mut state = ChannelState::Done;
            for agent in &agents {
                for merge_request in agent.merge_requests.iter().filter(|request| !is_final(request)) {
                    if !self.is_for_its_author(agent, merge_request)? {
                        state = ChannelState::Ready;
                    } else if state == ChannelState::Done {
                        state = ChannelState::Answered;
                    }
                }
            }
            (state, None)
        } else {
            (ChannelState::Quiet, None)
        };
        Ok(ChannelView {
            id: channel.id.clone(),
            title: channel.title.clone(),
            is_naming: self.naming().contains(&channel.id) && !channel.is_title_chosen && is_unnamed(&channel.title),
            project: channel.project.clone(),
            ticket_ref: channel.ticket_ref.clone(),
            summary: channel.summary.clone(),
            origin: channel.origin.clone(),
            state,
            state_detail,
            waiting_count: u32::try_from(waiting.len()).unwrap_or(u32::MAX),
            agent_count: u32::try_from(on_board().filter(|agent| agent.status != AgentStatus::Done).count())
                .unwrap_or(u32::MAX),
            active_at: channel.active_at.clone(),
            archived_at: channel.archived_at.clone(),
        })
    }

    pub fn channel_views(&self, is_archived: bool) -> Result<Vec<ChannelView>> {
        self.store()
            .list_channels(is_archived)?
            .iter()
            .map(|channel| self.channel_view(channel))
            .collect()
    }

    pub fn archived_channel_count(&self) -> Result<u32> {
        Ok(u32::try_from(self.store().list_channels(true)?.len()).unwrap_or(u32::MAX))
    }

    /// Tells the clients where a channel stands now.
    pub(super) fn emit_channel(&self, channel_id: Option<&str>) -> Result<()> {
        let channel = channel_id.map(|id| self.store().get_channel(id)).transpose()?.flatten();
        match channel {
            // A discussion is told with its merge request.
            Some(channel) if channel.discusses.is_some() => self.emit(Event::Deliveries),
            Some(channel) => self.emit(Event::Channel(Box::new(self.channel_view(&channel)?))),
            None => {}
        }
        Ok(())
    }

    pub(super) fn emit_notes(&self, channel_id: &str) -> Result<()> {
        self.emit(Event::Notes {
            channel_id: channel_id.to_owned(),
            decisions: self.store().list_decisions(channel_id)?,
            launches: self.launches_of(channel_id)?,
        });
        self.emit_channel(Some(channel_id))
    }

    fn patch_channel(&self, channel_id: &str, patch: ChannelPatch) -> Result<ChannelRecord> {
        let channel = self.store().update_channel(channel_id, patch)?;
        self.emit_channel(Some(channel_id))?;
        Ok(channel)
    }

    /// Something happened in a channel: it moves up the list and is not archived for a while.
    pub(super) fn touch_channel(&self, channel_id: &str) -> Result<()> {
        if self.store().get_channel(channel_id)?.is_some() {
            let patch = ChannelPatch {
                active_at: Some(iso(self.now())),
                ..ChannelPatch::default()
            };
            self.patch_channel(channel_id, patch)?;
        }
        Ok(())
    }

    /// A page of a thread, with what its messages show.
    pub fn thread(&self, channel_id: Option<&str>, before: Option<&str>, after: Option<&str>) -> Result<ThreadView> {
        if let Some(id) = channel_id {
            self.store().require_channel(id)?;
        }
        let (messages, has_more) = self.store().list_thread(channel_id, before, after, PAGE_MESSAGES)?;
        let catalogue = self.catalogue();
        let (agents, decisions, launches) = match channel_id {
            Some(id) => (
                self.store().channel_agents(id)?,
                self.store().list_decisions(id)?,
                self.launches_of(id)?,
            ),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        Ok(ThreadView {
            channel_id: channel_id.map(str::to_owned),
            cards: self.store().cards_of(&messages)?,
            messages,
            agents: agents.iter().map(|agent| to_agent_view(agent, &catalogue)).collect(),
            decisions,
            launches,
            has_more,
        })
    }

    /// Opens a channel for a subject. `project` is the name of a declared project.
    pub fn create_channel(
        &self,
        title: &str,
        is_title_chosen: bool,
        project: Option<&str>,
        ticket_ref: Option<&str>,
    ) -> Result<ChannelRecord> {
        let repo_path = match project.map(str::trim).filter(|project| !project.is_empty()) {
            None => None,
            Some(name) => match self.projects().find_by_reference(name)? {
                Some(repo) => Some(repo.path),
                None => refuse!("projet inconnu : {name}", "unknown project: {name}"),
            },
        };
        let channel = self.store().create_channel(&NewChannel {
            title: clean_title(title)?,
            is_title_chosen,
            repo_path,
            ticket_ref: ticket_ref
                .map(str::trim)
                .filter(|reference| !reference.is_empty())
                .map(str::to_owned),
            origin: None,
        })?;
        self.emit_channel(Some(&channel.id))?;
        Ok(channel)
    }

    /// The user opens a channel; without a name, the discussion will give it one.
    pub fn open_channel(&self, input: &CreateChannelInput) -> Result<ChannelView> {
        let chosen = input.title.as_deref().map(str::trim).filter(|title| !title.is_empty());
        let channel = self.create_channel(
            chosen.unwrap_or(&unnamed_title()),
            chosen.is_some(),
            input.project.as_deref(),
            None,
        )?;
        self.channel_view(&channel)
    }

    fn naming(&self) -> MutexGuard<'_, HashSet<String>> {
        self.0.naming.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the first words of a channel should be read for its name and its summary. True once:
    /// the caller then reads them, and hands what came out to `end_naming`.
    pub fn start_naming(&self, channel_id: &str) -> Result<bool> {
        let channel = self.store().require_channel(channel_id)?;
        // The main session reads the summaries: none is drawn from a text of someone outside.
        let is_named = channel.summary.is_some() || channel.origin.is_some() || channel.discusses.is_some();
        if is_named || !self.naming().insert(channel.id.clone()) {
            return Ok(false);
        }
        self.emit_channel(Some(channel_id))?;
        Ok(true)
    }

    /// Names a channel after its first words, and sums it up. A name already given stays, and
    /// without an answer the words themselves make one.
    pub fn end_naming(&self, channel_id: &str, words: &str, answer: Option<&str>) -> Result<()> {
        self.naming().remove(channel_id);
        // Deleted meanwhile.
        let Some(channel) = self.store().get_channel(channel_id)? else {
            return Ok(());
        };
        let drawn = answer.and_then(parse_channel_name);
        let is_title_free = !channel.is_title_chosen && is_unnamed(&channel.title);
        let title = [drawn.as_ref().map_or("", |drawn| &drawn.title), words]
            .into_iter()
            .map(short_title)
            .find(|title| !title.is_empty())
            .filter(|_| is_title_free);
        let summary = drawn
            .map(|drawn| cut_at_word(&drawn.summary, SUMMARY_MAX_CHARS))
            .filter(|summary| !summary.is_empty() && channel.summary.is_none());
        let patch = ChannelPatch {
            title,
            summary: summary.map(Some),
            ..ChannelPatch::default()
        };
        self.patch_channel(channel_id, patch)?;
        Ok(())
    }

    /// The channel of a launch: the one it names, opened again if it was archived, or a new one in
    /// the name of the work.
    pub(super) fn channel_for_launch(
        &self,
        channel_id: Option<&str>,
        title: &str,
        ticket_ref: Option<&str>,
        repo_path: &str,
    ) -> Result<String> {
        let Some(id) = channel_id else {
            let channel = self.store().create_channel(&NewChannel {
                title: short_title(title),
                is_title_chosen: false,
                repo_path: Some(repo_path.to_owned()),
                ticket_ref: ticket_ref.map(str::to_owned),
                origin: None,
            })?;
            return Ok(channel.id);
        };
        let channel = self.store().require_channel(id)?;
        self.store().update_channel(
            id,
            ChannelPatch {
                repo_path: channel.repo_path.is_none().then(|| Some(repo_path.to_owned())),
                archived_at: Some(None),
                ..ChannelPatch::default()
            },
        )?;
        Ok(channel.id)
    }

    /// The user names a channel: nothing changes that name any more.
    pub fn rename_channel(&self, channel_id: &str, title: &str) -> Result<()> {
        self.store().require_channel(channel_id)?;
        let patch = ChannelPatch {
            title: Some(clean_title(title)?),
            is_title_chosen: Some(true),
            ..ChannelPatch::default()
        };
        self.patch_channel(channel_id, patch)?;
        Ok(())
    }

    /// A session names a channel and sums it up. A name the user chose stays.
    pub fn describe_channel(
        &self,
        channel_id: &str,
        title: Option<&str>,
        summary: Option<&str>,
        ticket_ref: Option<&str>,
    ) -> Result<String> {
        let channel = self.store().require_channel(channel_id)?;
        let is_kept = channel.is_title_chosen;
        if let Some(summary) = summary
            && summary.chars().count() > SUMMARY_MAX_CHARS
        {
            refuse!(
                "résumé : {SUMMARY_MAX_CHARS} caractères au plus",
                "summary: {SUMMARY_MAX_CHARS} characters at most"
            );
        }
        let non_empty = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        let patch = ChannelPatch {
            title: title.filter(|_| !is_kept).map(clean_title).transpose()?,
            summary: summary.map(non_empty),
            ticket_ref: ticket_ref.map(non_empty),
            ..ChannelPatch::default()
        };
        self.patch_channel(channel_id, patch)?;
        Ok(if title.is_some() && is_kept {
            "The user chose the name of this channel: it stays. The rest is recorded.".to_owned()
        } else {
            "Channel updated.".to_owned()
        })
    }

    /// Takes a channel and its agents off the list. Refused while one of them works.
    pub fn archive_channel(&self, channel_id: &str) -> Result<()> {
        let channel = self.store().require_channel(channel_id)?;
        let agents = self.store().channel_agents(channel_id)?;
        if agents
            .iter()
            .any(|agent| agent.archived_at.is_none() && agent.status == AgentStatus::Working)
        {
            refuse!(
                "un agent travaille dans {} : arrêtez-le d'abord",
                "an agent works in {}: stop it first",
                channel.title
            );
        }
        for agent in agents.iter().filter(|agent| agent.archived_at.is_none()) {
            self.archive(&agent.id)?;
        }
        self.close_thread_cards(channel_id)?;
        let patch = ChannelPatch {
            archived_at: Some(Some(iso(self.now()))),
            ..ChannelPatch::default()
        };
        self.patch_channel(channel_id, patch)?;
        Ok(())
    }

    /// Archives a channel and says so in the thread it was asked from, with an undo.
    pub fn archive_channel_aloud(&self, channel_id: &str, thread: Option<&str>) -> Result<()> {
        self.archive_channel(channel_id)?;
        let title = self.store().require_channel(channel_id)?.title;
        let extras = MessageExtras {
            channel_id: thread.filter(|id| *id != channel_id).map(str::to_owned),
            actions: vec![MessageAction::Undo {
                target: UndoTarget::Archive {
                    channel_id: channel_id.to_owned(),
                },
                is_undone: false,
            }],
            ..MessageExtras::notice(MessageTopic::Archive)
        };
        self.post_message(&tr!("{title} archivé", "{title} archived"), None, extras)?;
        Ok(())
    }

    /// The user writes in a channel: it is back on the board, and its reports have his answer.
    pub fn take_up_channel(&self, channel_id: &str) -> Result<()> {
        self.reopen_channel(channel_id)?;
        self.settle_reports(channel_id)
    }

    pub fn reopen_channel(&self, channel_id: &str) -> Result<()> {
        if self.store().require_channel(channel_id)?.archived_at.is_none() {
            return Ok(());
        }
        let patch = ChannelPatch {
            archived_at: Some(None),
            active_at: Some(iso(self.now())),
            ..ChannelPatch::default()
        };
        self.patch_channel(channel_id, patch)?;
        Ok(())
    }

    /// Closes the cards of a channel that belong to no agent: nobody will answer them there.
    fn close_thread_cards(&self, channel_id: &str) -> Result<()> {
        for card in self.store().open_cards()? {
            if card.channel_id.as_deref() == Some(channel_id) {
                let card = self
                    .store()
                    .set_card_state(&card.id, crate::contract::CardState::Closed, None)?;
                self.emit_card(&card)?;
            }
        }
        Ok(())
    }

    /// What stands against deleting a channel, and the launches elsewhere that wait for it.
    pub fn channel_deletion(&self, channel_id: &str) -> Result<ChannelDeletionView> {
        self.store().require_channel(channel_id)?;
        let agents = self.store().channel_agents(channel_id)?;
        let refusal = if agents.iter().any(is_active) {
            Some(tr!(
                "Un agent n'a pas fini son travail dans ce channel.",
                "An agent has not finished its work in this channel."
            ))
        } else {
            agents.iter().find(|agent| has_unmerged_code(agent)).map(|agent| {
                tr!(
                    "Le code de {} n'est pas mergé.",
                    "The code of {} is not merged.",
                    agent.title
                )
            })
        };
        let dependents = self
            .store()
            .list_launches()?
            .into_iter()
            .filter(|launch| {
                launch.view.channel_id != channel_id
                    && launch.view.conditions.iter().any(|condition| {
                        matches!(condition, LaunchCondition::AgentMerged { agent_id, .. }
                            if agents.iter().any(|agent| &agent.id == agent_id))
                    })
            })
            .map(|launch| launch.view.title)
            .collect();
        Ok(ChannelDeletionView { refusal, dependents })
    }

    /// Deletes a channel for good, once the user confirmed it in the interface.
    pub fn delete_channel(&self, channel_id: &str) -> Result<()> {
        if let Some(refusal) = self.channel_deletion(channel_id)?.refusal {
            refuse!("suppression refusée. {refusal}", "deletion refused. {refusal}");
        }
        for agent in self.store().channel_agents(channel_id)? {
            if agent.archived_at.is_none() {
                self.archive(&agent.id)?;
            }
        }
        self.store().delete_channel(channel_id)?;
        self.emit(Event::ChannelRemoved(channel_id.to_owned()));
        Ok(())
    }

    pub fn found_projects(&self) -> Result<Vec<ProjectSummary>> {
        self.projects().found(&self.0.deps.claude_state_path)
    }

    /// Archives the channels that are over: merged for a while, or quiet for longer. One that holds
    /// code that is not merged is never put away without asking.
    pub fn sweep_channels(&self) -> Result<()> {
        let days = |key| -> Result<Duration> { Ok(Duration::days(self.number_setting(key)?.into())) };
        let (merged_for, quiet_for) = (days(MERGED_DAYS)?, days(QUIET_DAYS)?);
        for discussion in self.store().list_discussions()? {
            if parse_iso(&discussion.active_at).is_some_and(|active_at| self.now() - active_at >= quiet_for) {
                self.store().delete_channel(&discussion.id)?;
            }
        }
        for channel in self.store().list_channels(false)? {
            let Some(active_at) = parse_iso(&channel.active_at) else {
                continue;
            };
            let idle = self.now() - active_at;
            if idle < merged_for.min(quiet_for) {
                continue;
            }
            match self.channel_view(&channel)?.state {
                ChannelState::Merged if idle >= merged_for => self.archive_channel_aloud(&channel.id, None)?,
                ChannelState::Quiet | ChannelState::Ready | ChannelState::Done if idle >= quiet_for => {
                    let agents = self.store().channel_agents(&channel.id)?;
                    // What is pushed on an assigned merge request next is reviewed here.
                    if self.is_following_assigned(&agents)? {
                        continue;
                    }
                    if agents.iter().any(has_unmerged_code) {
                        self.ask_to_archive(&channel)?;
                    } else {
                        self.archive_channel_aloud(&channel.id, None)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn ask_to_archive(&self, channel: &ChannelRecord) -> Result<()> {
        let option = |label: String, is_advised| CardOption {
            label,
            detail: None,
            is_advised,
        };
        // Its message makes the channel active again: the question comes back after another quiet spell.
        self.post_card_message(
            NewCard {
                channel_id: Some(channel.id.clone()),
                agent_id: None,
                kind: CardKind::Question,
                content: CardContent {
                    title: tr!("Que faire de ce channel ?", "What should become of this channel?"),
                    body: Some(tr!(
                        "Rien n'y a bougé depuis un moment, mais son code n'est pas mergé.",
                        "Nothing has moved here for a while, but its code is not merged."
                    )),
                    options: vec![
                        option(tr!("Le garder ouvert", "Keep it open"), true),
                        option(tr!("L'archiver quand même", "Archive it anyway"), false),
                        option(tr!("Relancer le travail", "Get the work going again"), false),
                    ],
                    ..CardContent::default()
                },
            },
            "",
        )?;
        Ok(())
    }

    /// Takes back what a message tells: a message handed to a channel, an archiving, a setting, a habit.
    /// A route is undone by the caller first, which holds the runs of the threads.
    pub fn undo(&self, message_id: &str, target: &UndoTarget) -> Result<()> {
        match target {
            UndoTarget::Route { message_id } => {
                self.store().delete_messages(std::slice::from_ref(message_id))?;
                self.emit(Event::Withdrawn(vec![message_id.clone()]));
            }
            UndoTarget::Archive { channel_id } => self.reopen_channel(channel_id)?,
            UndoTarget::Setting { change_id } => self.undo_setting(change_id)?,
            UndoTarget::Habit { habit_id } => self.remove_habit(habit_id)?,
        }
        let undone = MessageAction::Undo {
            target: target.clone(),
            is_undone: true,
        };
        let message = self.store().set_message_actions(message_id, &[undone])?;
        self.emit(Event::Message(Box::new(message)));
        Ok(())
    }

    /// The undo a message offers, refused when it is done already.
    pub fn undo_target(&self, message_id: &str) -> Result<UndoTarget> {
        let message = self.store().get_message(message_id)?;
        let action = message.and_then(|message| {
            message.actions.into_iter().find_map(|action| match action {
                MessageAction::Undo {
                    target,
                    is_undone: false,
                } => Some(target),
                _ => None,
            })
        });
        match action {
            Some(target) => Ok(target),
            None => refuse!("il n'y a plus rien à annuler", "there is nothing left to undo"),
        }
    }

    /// Introduces the channels an earlier board became: what each holds, and what waits in it.
    /// Written without a model, from the registry alone.
    pub fn introduce_converted_channels(&self) -> Result<()> {
        if self.store().get_value(CONVERTED_KEY)?.is_none() {
            return Ok(());
        }
        let mut channels = self.store().list_channels(false)?;
        channels.extend(self.store().list_channels(true)?);
        for channel in channels {
            if channel.summary.is_some() {
                continue;
            }
            let agents = self.store().channel_agents(&channel.id)?;
            let lines: Vec<String> = agents.iter().map(describe_work).collect();
            let summary = match agents.as_slice() {
                [only] => tr!(
                    "Un travail repris du board, sur {}",
                    "One work taken over from the board, on {}",
                    only.repo_name
                ),
                _ => tr!(
                    "{} travaux repris du board",
                    "{} works taken over from the board",
                    agents.len()
                ),
            };
            self.store().update_channel(
                &channel.id,
                ChannelPatch {
                    summary: Some(Some(summary)),
                    ..ChannelPatch::default()
                },
            )?;
            let extras = MessageExtras {
                channel_id: Some(channel.id.clone()),
                ..MessageExtras::default()
            };
            self.store()
                .add_message(MessageRole::Assistant, &lines.join("\n\n"), None, extras)?;
            for agent in agents.iter().filter(|agent| agent.archived_at.is_none()) {
                self.card_what_waits(agent)?;
            }
        }
        Ok(())
    }

    /// The card of an agent that already waited for the user before cards existed.
    fn card_what_waits(&self, agent: &AgentRecord) -> Result<()> {
        let reason = agent.status_reason.clone().unwrap_or_default();
        let plan = agent.current_step().filter(|step| step.submitted_at.is_some());
        let (kind, content) = match (plan, agent.status) {
            (Some(step), _) => (CardKind::Plan, plan_card(agent, step)),
            (None, AgentStatus::Waiting) => (CardKind::Question, CardContent::from(reason.as_str())),
            (None, AgentStatus::Blocked) => (CardKind::Block, block_card(agent, &reason)),
            _ => return Ok(()),
        };
        let card = self.agent_card(agent, kind, content)?;
        let extras = MessageExtras {
            kind: Some(MessageKind::Card),
            card_id: Some(card.id),
            ..MessageExtras::default()
        };
        self.store()
            .add_message(MessageRole::Assistant, "", Some(&agent.id), extras)?;
        Ok(())
    }
}

/// The card of a plan: its goal, then every other field the step handed over, in the order the
/// brick asks for them. An empty one, such as a plan that leaves no choice, is left out.
pub(super) fn plan_card(agent: &AgentRecord, step: &crate::store::StepRecord) -> CardContent {
    let fields = || step.output.iter().flatten();
    CardContent {
        title: tr!("Plan de {}", "Plan of {}", agent.title),
        body: fields()
            .find(|(name, _)| name.as_str() == PLAN_GOAL)
            .map(|(_, text)| text.clone()),
        sections: fields()
            .filter(|(name, text)| name.as_str() != PLAN_GOAL && !says_nothing(text))
            .map(|(name, text)| StepField {
                name: name.clone(),
                text: text.clone(),
            })
            .collect(),
        step_id: Some(step.id.clone()),
        version: Some(step.submissions),
        suggestions: vec![
            tr!("Quel est le plus gros risque ?", "What is the biggest risk?"),
            tr!("Propose plus simple", "Suggest something simpler"),
        ],
        ..CardContent::default()
    }
}

pub(super) fn block_card(agent: &AgentRecord, reason: &str) -> CardContent {
    CardContent {
        title: tr!("{} est bloqué", "{} is blocked", agent.title),
        body: Some(reason.to_owned()),
        ..CardContent::default()
    }
}

fn describe_work(agent: &AgentRecord) -> String {
    let steps: Vec<&str> = agent
        .steps
        .iter()
        .filter(|step| step.is_finished())
        .map(|step| step.name.as_str())
        .collect();
    let ticket = agent.ticket().map(|ticket| format!(" ({ticket})")).unwrap_or_default();
    let mut lines = vec![format!("**{}**{ticket}", agent.title)];
    if !steps.is_empty() {
        lines.push(tr!("Fait : {}.", "Done: {}.", steps.join(", ")));
    }
    if let Some(step) = agent.current_step() {
        lines.push(tr!("En cours : {}.", "Under way: {}.", step.name));
    }
    for merge_request in &agent.merge_requests {
        lines.push(format!("[MR]({})", merge_request.url));
    }
    lines.join("\n")
}
