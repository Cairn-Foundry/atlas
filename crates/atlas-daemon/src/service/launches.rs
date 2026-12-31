// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Atlas starts by itself: the launches that wait for a merge or a date, the agents a restart
//! interrupted, and how many sessions it may open that way.

use atlas_link::settings::{ALLOW, ALLOW_LAUNCH, RESUME, SESSIONS};
use chrono::Duration;
use serde::Deserialize;
use serde_json::Value;

use crate::clock::{iso, parse_iso};
use crate::contract::{
    AgentStatus, CardAnswerInput, CardContent, CardKind, CardView, CreateAgentInput, LaunchCondition,
    MergeRequestState, PlannedLaunchView, SettingInput, SettingScope, inline_issues,
};
use crate::error::{Result, refuse};
use crate::forge::parse_merge_request_url;
use crate::language::tr;
use crate::store::{AgentRecord, MessageExtras, NewCard, PlannedLaunch};

use super::AgentService;
use super::scripts::MOST_FAILURES;

/// Readings of a merge request that may fail in a row before the master is asked: a forge down for
/// a moment is not a problem of the launch.
const MAX_FAILED_READINGS: u32 = 10;
/// Between two runs of the script a condition waits for.
const CHECK_EVERY: Duration = Duration::minutes(10);

/// A condition as a session writes it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ConditionInput {
    pub agent_id: Option<String>,
    pub mr_url: Option<String>,
    pub at: Option<String>,
    pub check: Option<CheckInput>,
}

/// Something only a script can tell, tried before it is kept.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckInput {
    pub about: String,
    pub script: String,
}

pub(super) enum Progress {
    Met,
    Waiting,
    Problem(String),
}

impl AgentService {
    pub(super) fn launches_of(&self, channel_id: &str) -> Result<Vec<PlannedLaunchView>> {
        Ok(self
            .store()
            .list_launches()?
            .into_iter()
            .map(|launch| launch.view)
            .filter(|launch| launch.channel_id == channel_id)
            .collect())
    }

    /// A condition in a few words, for the lists of channels and of tasks.
    pub fn describe_condition(&self, condition: &LaunchCondition) -> String {
        match condition {
            LaunchCondition::AgentMerged { label, .. } => tr!("Attend {label}", "Waits for {label}"),
            LaunchCondition::MergeRequestMerged { url } => {
                let what = parse_merge_request_url(url).map_or_else(
                    || url.clone(),
                    |reference| format!("{} {}", reference.project, reference.number),
                );
                tr!("Attend le merge de {what}", "Waits for the merge of {what}")
            }
            LaunchCondition::Date { at } => {
                let day = at.split('T').next().unwrap_or(at);
                tr!("Attend le {day}", "Waits for {day}")
            }
            LaunchCondition::Check { about, .. } => tr!("Attend : {about}", "Waits for: {about}"),
        }
    }

    pub(super) fn read_condition(&self, input: ConditionInput) -> Result<LaunchCondition> {
        match (input.agent_id, input.mr_url, input.at, input.check) {
            (Some(agent_id), None, None, None) => {
                let agent = self.store().require_agent(&agent_id)?;
                Ok(LaunchCondition::AgentMerged {
                    agent_id,
                    label: agent.ticket_ref,
                    merge_requests: agent
                        .merge_requests
                        .into_iter()
                        .map(|merge_request| merge_request.url)
                        .collect(),
                })
            }
            (None, Some(url), None, None) if parse_merge_request_url(&url).is_some() => {
                Ok(LaunchCondition::MergeRequestMerged { url })
            }
            (None, None, Some(at), None) if parse_iso(&at).is_some() => Ok(LaunchCondition::Date { at }),
            (None, None, None, Some(check)) if !check.about.trim().is_empty() => {
                let script = check.script.trim().to_owned();
                self.check_script(&script)?;
                Ok(LaunchCondition::Check {
                    about: check.about.trim().to_owned(),
                    script,
                    next_at: None,
                    failures: 0,
                })
            }
            _ => refuse!(
                "condition : un seul de agentId, mrUrl (lien d'une MR), at (date ISO avec fuseau) ou check (about et script)",
                "condition: exactly one of agentId, mrUrl (link of an MR), at (ISO date with its offset) or check (about and script)"
            ),
        }
    }

    /// Keeps a launch in its channel, opened in its name when it gives none. What it names is
    /// checked now rather than the day it leaves.
    fn keep_launch(&self, input: &Value, conditions: &[LaunchCondition]) -> Result<PlannedLaunch> {
        let launch = read_launch(input)?;
        let repo = self.launch_repo(&launch)?;
        self.launch_steps(&launch)?;
        let channel_id = self.launch_channel(&launch, &repo.path)?;
        let title = launch.title.unwrap_or(launch.ticket_ref);
        let kept = self
            .store()
            .add_launch(&channel_id, &title, &input.to_string(), conditions)?;
        self.emit_notes(&channel_id)?;
        Ok(kept)
    }

    /// Holds a big launch until the master agrees, unless a setting lets it go: none then.
    pub fn hold_launch(&self, input: &Value) -> Result<Option<String>> {
        let launch = read_launch(input)?;
        let channel = match &launch.channel_id {
            Some(id) => Some(self.store().require_channel(id)?),
            None => None,
        };
        if self.setting(ALLOW_LAUNCH, channel.as_ref())? == ALLOW {
            return Ok(None);
        }
        let kept = self.keep_launch(input, &[])?;
        let waits = tr!("Attend votre accord", "Waits for your agreement");
        self.store().update_launch(&kept.view.id, &[], Some(&waits))?;
        self.post_card_message(
            NewCard {
                channel_id: Some(kept.view.channel_id.clone()),
                agent_id: None,
                kind: CardKind::Confirmation,
                content: CardContent {
                    title: tr!("Lancer {} ?", "Launch {}?", kept.view.title),
                    body: launch.reason,
                    launch_id: Some(kept.view.id),
                    setting: Some(SettingInput {
                        key: ALLOW_LAUNCH.to_owned(),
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
        self.emit_notes(&kept.view.channel_id)?;
        Ok(Some(
            "A big piece of work waits for the master: a card asks him, and Atlas launches it once he accepts. Do not announce it as launched."
                .to_owned(),
        ))
    }

    /// What the master answered to a launch held for him.
    pub(super) async fn answer_launch(&self, card: &CardView, input: &CardAnswerInput) -> Result<()> {
        let Some(launch_id) = &card.content.launch_id else {
            return Ok(());
        };
        match input {
            CardAnswerInput::Approve => self.start_launch(launch_id).await,
            CardAnswerInput::ApproveAlways => {
                if let Some(setting) = &card.content.setting {
                    self.set_setting(setting)?;
                }
                self.start_launch(launch_id).await
            }
            CardAnswerInput::Refuse | CardAnswerInput::Reply { .. } => self.cancel_launch(launch_id),
        }
    }

    /// Keeps a launch until its conditions hold. `input` is what `launch_agent` was given; its
    /// branch is only made when it leaves, from the code as it is then.
    pub fn plan_launch(&self, input: &Value, conditions: Vec<ConditionInput>) -> Result<String> {
        let conditions = conditions
            .into_iter()
            .map(|condition| self.read_condition(condition))
            .collect::<Result<Vec<_>>>()?;
        let planned = self.keep_launch(input, &conditions)?;
        let (channel_id, title) = (&planned.view.channel_id, &planned.view.title);
        let waits: Vec<String> = conditions
            .iter()
            .map(|condition| self.describe_condition(condition))
            .collect();
        let extras = MessageExtras {
            channel_id: Some(channel_id.to_owned()),
            ..MessageExtras::default()
        };
        self.post_message(&format!("{title} : {}.", waits.join(", ")), None, extras)?;
        Ok(format!(
            "Launch planned, launchId {}. Atlas starts it by itself once its conditions hold.",
            planned.view.id
        ))
    }

    pub fn cancel_launch(&self, launch_id: &str) -> Result<()> {
        let launch = self.require_launch(launch_id)?;
        self.store().take_launch(launch_id)?;
        self.emit_notes(&launch.view.channel_id)
    }

    fn require_launch(&self, launch_id: &str) -> Result<PlannedLaunch> {
        match self.store().get_launch(launch_id)? {
            Some(launch) => Ok(launch),
            None => refuse!("ce lancement n'attend plus", "this launch no longer waits"),
        }
    }

    /// Starts a launch now, whatever its conditions: they hold, or the master said so.
    pub async fn start_launch(&self, launch_id: &str) -> Result<()> {
        let launch = self.require_launch(launch_id)?;
        // Out of the registry before the first await: it leaves once.
        if !self.store().take_launch(launch_id)? {
            return Ok(());
        }
        let channel_id = launch.view.channel_id.clone();
        let mut input = read_launch(&serde_json::from_str(&launch.input)?)?;
        input.channel_id = Some(channel_id.clone());
        let started = self.launch(input).await;
        if let Err(error) = &started {
            let kept =
                self.store()
                    .add_launch(&channel_id, &launch.view.title, &launch.input, &launch.view.conditions)?;
            self.report_launch(&kept, &error.to_string())?;
        }
        self.emit_notes(&channel_id)?;
        started.map(drop)
    }

    /// Asks the master about a launch that cannot leave by itself any more.
    fn report_launch(&self, launch: &PlannedLaunch, problem: &str) -> Result<()> {
        self.store()
            .update_launch(&launch.view.id, &launch.view.conditions, Some(problem))?;
        self.post_card_message(
            NewCard {
                channel_id: Some(launch.view.channel_id.clone()),
                agent_id: None,
                kind: CardKind::Question,
                content: CardContent {
                    title: tr!("{} ne peut pas partir", "{} cannot start", launch.view.title),
                    body: Some(problem.to_owned()),
                    suggestions: vec![
                        tr!("Lance-le maintenant", "Start it now"),
                        tr!("Annule ce lancement", "Cancel this launch"),
                    ],
                    ..CardContent::default()
                },
            },
            "",
        )?;
        self.emit_notes(&launch.view.channel_id)
    }

    /// Looks at each launch that waits, and starts those whose conditions hold.
    pub async fn advance_launches(&self) -> Result<()> {
        for mut launch in self.store().list_launches()? {
            if launch.view.problem.is_some() {
                continue;
            }
            let known = launch.view.conditions.clone();
            let mut is_ready = true;
            let mut problem = None;
            for condition in &mut launch.view.conditions {
                match self.read_progress(condition).await? {
                    Progress::Met => {}
                    Progress::Waiting => is_ready = false,
                    Progress::Problem(found) => {
                        problem = Some(found);
                        break;
                    }
                }
            }
            if let Some(problem) = problem {
                self.report_launch(&launch, &problem)?;
                continue;
            }
            if launch.view.conditions != known {
                self.store()
                    .update_launch(&launch.view.id, &launch.view.conditions, None)?;
            }
            if is_ready
                && self.has_room()?
                && let Err(error) = self.start_launch(&launch.view.id).await
            {
                // The master was asked about it already: the other launches still get their turn.
                tracing::warn!("{}", tr!("lancement prévu : {error}", "planned launch: {error}"));
            }
        }
        Ok(())
    }

    pub(super) async fn read_progress(&self, condition: &mut LaunchCondition) -> Result<Progress> {
        match condition {
            LaunchCondition::Date { at } => Ok(match parse_iso(at) {
                Some(at) if at <= self.now() => Progress::Met,
                _ => Progress::Waiting,
            }),
            LaunchCondition::MergeRequestMerged { url } => self.read_merge(url).await,
            LaunchCondition::Check {
                about,
                script,
                next_at,
                failures,
            } => {
                if next_at.as_deref().and_then(parse_iso).is_some_and(|at| at > self.now()) {
                    return Ok(Progress::Waiting);
                }
                *next_at = Some(iso(self.now() + CHECK_EVERY));
                match self.has_found(script).await {
                    Ok(has_found) => {
                        *failures = 0;
                        Ok(if has_found { Progress::Met } else { Progress::Waiting })
                    }
                    Err(error) => {
                        *failures += 1;
                        Ok(if *failures < MOST_FAILURES {
                            Progress::Waiting
                        } else {
                            Progress::Problem(tr!(
                                "Je n'arrive plus à vérifier : {about} ({error}).",
                                "I can no longer check: {about} ({error})."
                            ))
                        })
                    }
                }
            }
            LaunchCondition::AgentMerged {
                agent_id,
                label,
                merge_requests,
            } => {
                // The links are copied while the agent is there: the condition outlives it.
                let agent = self.store().get_agent(agent_id)?;
                for merge_request in agent.iter().flat_map(|agent| &agent.merge_requests) {
                    if !merge_requests.contains(&merge_request.url) {
                        merge_requests.push(merge_request.url.clone());
                    }
                }
                let is_over = agent
                    .as_ref()
                    .is_none_or(|agent| agent.archived_at.is_some() || agent.status == AgentStatus::Done);
                if merge_requests.is_empty() {
                    return Ok(if is_over {
                        Progress::Problem(tr!(
                            "{label} s'est terminé sans ouvrir de MR.",
                            "{label} ended without opening an MR."
                        ))
                    } else {
                        Progress::Waiting
                    });
                }
                for url in merge_requests.iter() {
                    match self.read_merge(url).await? {
                        Progress::Met => {}
                        other => return Ok(other),
                    }
                }
                // Another repository may still open its own merge request.
                Ok(if is_over { Progress::Met } else { Progress::Waiting })
            }
        }
    }

    async fn read_merge(&self, url: &str) -> Result<Progress> {
        let Some(reference) = parse_merge_request_url(url) else {
            return Ok(Progress::Problem(tr!(
                "Lien de MR illisible : {url}",
                "Unreadable MR link: {url}"
            )));
        };
        match self.0.deps.forge.read(reference).await {
            Ok(reading) => {
                self.failed_readings().remove(url);
                Ok(match reading.state {
                    MergeRequestState::Merged => Progress::Met,
                    MergeRequestState::Closed => Progress::Problem(tr!(
                        "La MR attendue a été fermée sans être mergée : {url}",
                        "The awaited MR was closed without being merged: {url}"
                    )),
                    _ => Progress::Waiting,
                })
            }
            Err(error) => {
                let mut failed = self.failed_readings();
                let count = failed.entry(url.to_owned()).or_default();
                *count += 1;
                if *count < MAX_FAILED_READINGS {
                    return Ok(Progress::Waiting);
                }
                failed.remove(url);
                Ok(Progress::Problem(tr!(
                    "La MR attendue ne se lit plus ({error}) : {url}",
                    "The awaited MR cannot be read any more ({error}): {url}"
                )))
            }
        }
    }

    /// Whether Atlas may open one more session by itself. What the master asks for never waits.
    pub(super) fn has_room(&self) -> Result<bool> {
        Ok(!self.is_quota_spent()? && self.working_sessions()? < self.session_limit()?)
    }

    pub(super) fn session_limit(&self) -> Result<usize> {
        Ok(usize::try_from(self.number_setting(SESSIONS)?).unwrap_or(usize::MAX))
    }

    pub(super) fn working_sessions(&self) -> Result<usize> {
        let agents = self.store().list_agents(false)?;
        let is_working =
            |agent: &&AgentRecord| agent.status == AgentStatus::Working && self.has_live_session(&agent.id);
        Ok(agents.iter().filter(is_working).count())
    }

    /// Resumes the agents a restart of Atlas interrupted at work, as room allows.
    pub fn resume_interrupted(&self) -> Result<()> {
        if !self.is_on(RESUME, None)? {
            return Ok(());
        }
        while self.has_room()? {
            let Some(agent_id) = self.interrupted().pop_front() else {
                break;
            };
            let Some(agent) = self.store().get_agent(&agent_id)? else {
                continue;
            };
            // The master may have resumed, stopped or archived it since.
            let is_waiting = agent.archived_at.is_none()
                && agent.status == AgentStatus::Blocked
                && !self.has_live_session(&agent_id);
            if !is_waiting {
                continue;
            }
            if let Err(error) = self.resume(&agent_id, None) {
                tracing::warn!(
                    "{}",
                    tr!(
                        "reprise de {} impossible : {error}",
                        "{} could not be resumed: {error}",
                        agent.ticket_ref
                    )
                );
            }
        }
        Ok(())
    }
}

fn read_launch(input: &Value) -> Result<CreateAgentInput> {
    let launch: CreateAgentInput = match serde_json::from_value(input.clone()) {
        Ok(launch) => launch,
        Err(error) => refuse!("lancement illisible : {error}", "unreadable launch: {error}"),
    };
    match launch.validated() {
        Ok(launch) => Ok(launch),
        Err(issues) => refuse!(
            "lancement refusé : {}",
            "launch refused: {}",
            inline_issues(&issues, true)
        ),
    }
}
