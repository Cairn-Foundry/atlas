// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sensitive actions of a session: held until the master decides, unless a setting lets them go.

use atlas_link::settings::ALLOW;
use tokio::sync::oneshot;

use crate::clock::iso;
use crate::contract::{
    AgentStatus, CardAnswerInput, CardContent, CardKind, CardState, CardView, SettingInput, SettingScope,
};
use crate::error::{Result, refuse};
use crate::language::tr;
use crate::sensitive::Sensitive;
use crate::store::{AgentPatch, NewCard};

use super::AgentService;

const COMMAND_MAX_CHARS: usize = 1500;

/// Who asks to run a sensitive action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Requester {
    Agent(String),
    /// The session of a thread; the main one has no channel.
    Thread(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Permission {
    Allowed,
    /// Refused, with what the session is told.
    Denied(String),
}

fn setting_of(kind: Sensitive) -> String {
    format!("allow.{}", kind.as_str())
}

fn title_of(kind: Sensitive) -> String {
    match kind {
        Sensitive::Merge => tr!("Merger ou déployer ?", "Merge or deploy?"),
        Sensitive::Write => tr!("Écrire en votre nom ?", "Write in your name?"),
        Sensitive::Install => tr!("Installer ou changer votre système ?", "Install or change your system?"),
        Sensitive::Delete => tr!("Supprimer pour de bon ?", "Delete for good?"),
    }
}

/// Withdraws the confirmation of a session that stopped waiting: closed, or its call given up.
struct Asked {
    service: AgentService,
    card_id: String,
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.service.confirmations().remove(&self.card_id);
        let closed = self
            .service
            .store()
            .get_card(&self.card_id)
            .and_then(|card| match card {
                Some(card) if card.state == CardState::Open => {
                    let card = self.service.store().set_card_state(&card.id, CardState::Closed, None)?;
                    self.service.emit_card(&card)
                }
                _ => Ok(()),
            });
        if let Err(error) = closed {
            tracing::error!("{}", tr!("confirmation : {error}", "confirmation: {error}"));
        }
    }
}

impl AgentService {
    /// Whether a session may run `command`. Waits for the master as long as it takes: only this
    /// session is held.
    pub async fn ask_permission(&self, requester: Requester, kind: Sensitive, command: &str) -> Result<Permission> {
        let key = setting_of(kind);
        let agent = match &requester {
            Requester::Agent(id) => Some(self.store().require_agent(id)?),
            Requester::Thread(_) => None,
        };
        let channel_id = match (&agent, &requester) {
            (Some(agent), _) => agent.channel.as_ref().map(|channel| channel.id.clone()),
            (None, Requester::Thread(channel_id)) => channel_id.clone(),
            (None, Requester::Agent(_)) => None,
        };
        let channel = match &channel_id {
            Some(id) => self.store().get_channel(id)?,
            None => None,
        };
        if self.setting(&key, channel.as_ref())? == ALLOW {
            return Ok(Permission::Allowed);
        }
        let who = match &agent {
            Some(agent) => tr!(
                "L'agent sur {} veut lancer :",
                "The agent on {} wants to run:",
                agent.title
            ),
            None => tr!("Je veux lancer :", "I want to run:"),
        };
        let card = self.post_card_message(
            NewCard {
                channel_id,
                agent_id: agent.as_ref().map(|agent| agent.id.clone()),
                kind: CardKind::Confirmation,
                content: CardContent {
                    title: title_of(kind),
                    body: Some(who),
                    command: Some(command.chars().take(COMMAND_MAX_CHARS).collect()),
                    // What `ApproveAlways` allows from then on.
                    setting: Some(SettingInput {
                        key,
                        value: Some(ALLOW.to_owned()),
                        scope: match channel.and_then(|channel| channel.project) {
                            Some(name) => SettingScope::Project { name },
                            None => SettingScope::Everywhere,
                        },
                    }),
                    ..CardContent::default()
                },
            },
            "",
        )?;
        let (settle, settled) = oneshot::channel();
        self.confirmations().insert(card.id.clone(), settle);
        let asked = Asked {
            service: self.clone(),
            card_id: card.id,
        };
        if let Some(agent) = agent.as_ref().filter(|agent| agent.status == AgentStatus::Working) {
            self.update(
                &agent.id,
                AgentPatch {
                    status: Some(AgentStatus::Waiting),
                    status_reason: Some(Some(title_of(kind))),
                    waiting_since: Some(Some(iso(self.now()))),
                    ..AgentPatch::default()
                },
            )?;
        }
        let answer = settled.await;
        drop(asked);
        if let Some(agent) = &agent
            && let Some(now) = self.store().get_agent(&agent.id)?
            && now.status == AgentStatus::Waiting
            && now.archived_at.is_none()
        {
            self.update(&agent.id, self.back_to_work_patch(&now))?;
        }
        Ok(answer.unwrap_or_else(|_| {
            Permission::Denied("Atlas stopped waiting for the master: this action was not run.".to_owned())
        }))
    }

    /// Hands the decision of the master to the session that waits for it.
    pub(super) fn answer_confirmation(&self, card: &CardView, input: &CardAnswerInput) -> Result<()> {
        let Some(settle) = self.confirmations().remove(&card.id) else {
            refuse!(
                "la session qui demandait cette action n'attend plus",
                "the session that asked for this action no longer waits"
            );
        };
        if let (CardAnswerInput::ApproveAlways, Some(setting)) = (input, &card.content.setting) {
            self.set_setting(setting)?;
        }
        let permission = match input {
            CardAnswerInput::Approve | CardAnswerInput::ApproveAlways => Permission::Allowed,
            CardAnswerInput::Refuse => Permission::Denied(
                "The master refuses this action. Do not try it another way: go on without it, or ask him what he wants."
                    .to_owned(),
            ),
            CardAnswerInput::Reply { text } => Permission::Denied(format!(
                "The master did not allow this action. He says: {}",
                text.trim()
            )),
        };
        // The session may have gone a moment ago: its card closes all the same.
        let _ = settle.send(permission);
        Ok(())
    }

    /// Closes the confirmations a daemon that stopped left open: the calls that waited are gone.
    pub(super) fn close_lost_confirmations(&self) -> Result<()> {
        for card in self.store().open_cards()? {
            // A launch is kept in the registry: its confirmation still holds it.
            if card.kind == CardKind::Confirmation && card.content.launch_id.is_none() {
                self.store().set_card_state(&card.id, CardState::Closed, None)?;
            }
        }
        Ok(())
    }
}
