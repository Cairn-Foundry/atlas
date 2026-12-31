// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The cards the master answers in the interface: what they ask, what his answer does, and when
//! the work moving on without him closes them.

use atlas_link::settings::ADVISED;

use crate::contract::{
    AgentStatus, CardAnswerInput, CardContent, CardKind, CardState, CardView, DecisionAuthor, MessageKind,
    MessageSender, PlanDecision, PlanDecisionInput,
};
use crate::error::{Error, Result, refuse};
use crate::language::tr;
use crate::store::{AgentRecord, MessageExtras, NewCard, NewDecision};

use super::{AgentService, Event};

/// Replies offered at once.
pub const SUGGESTION_LIMIT: usize = 3;
/// Cards of an agent, closed once they mean nothing any more. The others than its report are what
/// it waits on.
const AGENT_CARDS: [CardKind; 4] = [CardKind::Question, CardKind::Block, CardKind::Plan, CardKind::Report];

/// Words for the session of a thread that did not come from its composer: the answer of the master to
/// a card that is no agent's, a task that starts, a request handed over from elsewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadMessage {
    /// None for the main thread.
    pub channel_id: Option<String>,
    pub text: String,
    /// None for the master himself.
    pub sender: Option<MessageSender>,
}

impl From<&str> for CardContent {
    fn from(title: &str) -> Self {
        Self {
            title: title.to_owned(),
            ..Self::default()
        }
    }
}

impl AgentService {
    pub(super) fn emit_card(&self, card: &CardView) -> Result<()> {
        self.emit(Event::Card(Box::new(card.clone())));
        self.emit_channel(card.channel_id.as_deref())
    }

    /// Shows a card in its thread, with `text` above it when there is one, and tells the master
    /// when it waits for him.
    pub fn post_card_message(&self, mut card: NewCard, text: &str) -> Result<CardView> {
        card.content.suggestions.truncate(SUGGESTION_LIMIT);
        let title = card.content.title.clone();
        let is_awaiting = card.kind.is_awaiting();
        let card = self.store().add_card(&card)?;
        self.emit_card(&card)?;
        let extras = MessageExtras {
            kind: Some(MessageKind::Card),
            channel_id: card.channel_id.clone(),
            card_id: Some(card.id.clone()),
            ..MessageExtras::default()
        };
        self.post_message(text, card.agent_id.as_deref(), extras)?;
        if is_awaiting {
            self.notify(&title)?;
        }
        Ok(card)
    }

    /// The card of an agent of this kind: the open one brought up to date, else a new one.
    pub(super) fn agent_card(&self, agent: &AgentRecord, kind: CardKind, mut content: CardContent) -> Result<CardView> {
        content.suggestions.truncate(SUGGESTION_LIMIT);
        let card = match self.store().open_card_of(&agent.id, kind)? {
            Some(open) => self.store().set_card_content(&open.id, &content)?,
            None => self.store().add_card(&NewCard {
                channel_id: agent.channel.as_ref().map(|channel| channel.id.clone()),
                agent_id: Some(agent.id.clone()),
                kind,
                content,
            })?,
        };
        self.emit_card(&card)?;
        Ok(card)
    }

    /// Closes the cards an agent no longer waits on: it works again, it is done, or it left.
    pub(super) fn close_stale_cards(&self, agent: &AgentRecord) -> Result<()> {
        let is_off = agent.archived_at.is_some();
        let has_plan = agent.current_step().is_some_and(|step| step.submitted_at.is_some());
        for kind in AGENT_CARDS {
            let is_current = !is_off
                && match kind {
                    CardKind::Report => true,
                    CardKind::Plan => has_plan,
                    CardKind::Question => agent.status == AgentStatus::Waiting,
                    _ => agent.status == AgentStatus::Blocked,
                };
            if is_current {
                continue;
            }
            while let Some(card) = self.store().open_card_of(&agent.id, kind)? {
                let card = self.store().set_card_state(&card.id, CardState::Closed, None)?;
                self.emit_card(&card)?;
            }
        }
        Ok(())
    }

    /// Settles a card with what the master answered, and keeps his choice among the decisions.
    fn settle_card(&self, card: &CardView, answer: &str) -> Result<()> {
        let card = self
            .store()
            .set_card_state(&card.id, CardState::Answered, Some(answer))?;
        self.emit_card(&card)?;
        if let Some(channel_id) = &card.channel_id {
            self.store().add_decision(&NewDecision {
                channel_id,
                agent_id: card.agent_id.as_deref(),
                author: DecisionAuthor::Master,
                subject: &card.content.title,
                choice: answer,
                reason: None,
            })?;
            self.emit_notes(channel_id)?;
        }
        Ok(())
    }

    /// Puts a card back to the master when what his answer was to do failed.
    fn reopen_card(&self, card_id: &str) -> Result<()> {
        let card = self.store().set_card_state(card_id, CardState::Open, None)?;
        self.emit_card(&card)
    }

    /// The master answers a card. What it does depends on whose card it is: an agent receives his
    /// words, an action goes on or not, a setting changes. The answer to a card of a thread itself
    /// is returned, for its session.
    pub async fn answer_card(&self, card_id: &str, input: CardAnswerInput) -> Result<Option<ThreadMessage>> {
        let card = self.store().require_card(card_id)?;
        if card.state != CardState::Open {
            refuse!(
                "cette carte n'attend plus de réponse",
                "this card no longer waits for an answer"
            );
        }
        if let CardAnswerInput::Reply { text } = &input
            && text.trim().is_empty()
        {
            refuse!("réponse vide", "empty answer");
        }
        let answer = match &input {
            CardAnswerInput::Reply { text } => text.trim().to_owned(),
            CardAnswerInput::Approve => tr!("Accepté", "Accepted"),
            CardAnswerInput::ApproveAlways => tr!("Accepté, toujours", "Accepted, always"),
            CardAnswerInput::Refuse => tr!("Refusé", "Refused"),
        };
        match card.kind {
            CardKind::Confirmation if card.content.launch_id.is_some() => {
                self.settle_card(&card, &answer)?;
                if let Err(error) = self.answer_launch(&card, &input).await {
                    self.reopen_card(&card.id)?;
                    return Err(error);
                }
                return Ok(match input {
                    CardAnswerInput::Reply { .. } => Some(ThreadMessage {
                        channel_id: card.channel_id,
                        text: tr!("{} : {answer}", "{}: {answer}", card.content.title),
                        sender: None,
                    }),
                    _ => None,
                });
            }
            CardKind::Confirmation => {
                self.answer_confirmation(&card, &input)?;
                self.settle_card(&card, &answer)?;
                return Ok(None);
            }
            CardKind::Setting => {
                match (&input, &card.content.setting) {
                    (CardAnswerInput::Approve | CardAnswerInput::ApproveAlways, Some(setting)) => {
                        self.set_setting(setting)?;
                    }
                    (CardAnswerInput::Reply { .. }, _) => {
                        refuse!("acceptez ou refusez ce réglage", "accept or refuse this setting")
                    }
                    _ => {}
                }
                self.settle_card(&card, &answer)?;
                return Ok(None);
            }
            // Read, with nothing to do about it.
            CardKind::Report if !matches!(input, CardAnswerInput::Reply { .. }) => {
                let card = self.store().set_card_state(&card.id, CardState::Answered, None)?;
                self.emit_card(&card)?;
                return Ok(None);
            }
            _ => {}
        }
        // The agent of a report is done: what comes next is for the channel.
        let answered_by = card.agent_id.clone().filter(|_| card.kind != CardKind::Report);
        let Some(agent_id) = answered_by else {
            self.settle_card(&card, &answer)?;
            return Ok(Some(ThreadMessage {
                channel_id: card.channel_id,
                text: tr!("{} : {answer}", "{}: {answer}", card.content.title),
                sender: None,
            }));
        };
        // Settled first: the agent working again would close the card without the answer.
        self.settle_card(&card, &answer)?;
        let done = match (card.kind, &card.content.step_id, card.content.version) {
            (CardKind::Plan, Some(step_id), Some(version)) => {
                let decision = match input {
                    CardAnswerInput::Reply { .. } => PlanDecision::RequestChanges { comment: answer },
                    CardAnswerInput::Refuse => PlanDecision::RequestChanges {
                        comment: "The master refuses this plan: propose another approach.".to_owned(),
                    },
                    _ => PlanDecision::Approve,
                };
                let input = PlanDecisionInput {
                    step_id: step_id.clone(),
                    version,
                    decision,
                };
                self.decide_plan(&agent_id, input).await
            }
            _ => self.send_to_agent(&agent_id, &answer).map(drop),
        };
        if let Err(error) = done {
            self.reopen_card(&card.id)?;
            return Err(error);
        }
        Ok(None)
    }

    /// An agent took a routine choice for the master, who can correct it later.
    pub fn record_decision(&self, agent_id: &str, subject: &str, choice: &str, reason: Option<&str>) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        if !self.is_on_for(ADVISED, &agent)? {
            return Err(Error::refusal(
                "The master makes every choice himself on this work: ask him with ask_user before going on.",
            ));
        }
        let (subject, choice) = (subject.trim(), choice.trim());
        if subject.is_empty() || choice.is_empty() {
            refuse!("subject et choice : texte vide", "subject and choice: empty text");
        }
        let Some(channel) = &agent.channel else {
            return Ok("This work has no channel any more: nothing to record, go on.".to_owned());
        };
        self.store().add_decision(&NewDecision {
            channel_id: &channel.id,
            agent_id: Some(agent_id),
            author: DecisionAuthor::Agent,
            subject,
            choice,
            reason: reason.map(str::trim).filter(|reason| !reason.is_empty()),
        })?;
        self.emit_notes(&channel.id)?;
        Ok("Recorded, the master can correct it. Go on without waiting.".to_owned())
    }

    /// The master corrects a choice made for him: whoever made it is told.
    pub fn correct_decision(&self, decision_id: &str, correction: &str) -> Result<Option<ThreadMessage>> {
        let correction = correction.trim();
        if correction.is_empty() {
            refuse!("correction vide", "empty correction");
        }
        let Some(decision) = self.store().get_decision(decision_id)? else {
            refuse!("décision inconnue : {decision_id}", "unknown decision: {decision_id}");
        };
        self.store().correct_decision(decision_id, correction)?;
        self.emit_notes(&decision.channel_id)?;
        let agent = match &decision.agent_id {
            Some(agent_id) => self.store().get_agent(agent_id)?,
            None => None,
        };
        let Some(agent) = agent.filter(|agent| agent.archived_at.is_none()) else {
            return Ok(Some(ThreadMessage {
                channel_id: Some(decision.channel_id),
                text: tr!(
                    "Je corrige « {} » : {correction}",
                    "I correct \"{}\": {correction}",
                    decision.subject
                ),
                sender: None,
            }));
        };
        self.send_to_agent(
            &agent.id,
            &format!(
                "The master corrects a choice you made. {}: you chose \"{}\". What he wants: {correction}",
                decision.subject, decision.choice
            ),
        )?;
        Ok(None)
    }
}
