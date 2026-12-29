// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Moving the tickets the agents work on, on their forge or on Jira: in progress, in review, then
//! done once everything is merged.

use std::collections::BTreeMap;

use atlas_link::settings::TICKETS;
use chrono::Duration;

use crate::brick::Brick;
use crate::clock::{iso, parse_iso};
use crate::contract::{AgentStatus, MergeRequestState, MessageKind, StepState};
use crate::error::Result;
use crate::forge::{IssueRef, parse_issue_url};
use crate::jira::JiraConnection;
use crate::language::tr;
use crate::store::{AgentRecord, MessageExtras, StepRecord, TicketMove};
use crate::ticket::Stage;

use super::{AgentService, blocking};

/// A forge may be down for a moment; past these tries, the master moves the ticket himself.
const TRIES: u32 = 3;
const TRY_AGAIN_AFTER: Duration = Duration::minutes(5);

/// Where a ticket is moved.
enum Tracker {
    Jira(JiraConnection, String),
    Forge(IssueRef),
}

impl Tracker {
    /// The ticket, as the master names it.
    fn ticket(&self) -> String {
        match self {
            Self::Jira(_, key) => key.clone(),
            Self::Forge(issue) => format!("{}#{}", issue.project.path, issue.number),
        }
    }
}

/// The stage two agents bring the ticket they share to: only when both are done is it.
fn together(one: Option<Stage>, other: Option<Stage>) -> Option<Stage> {
    if one == other {
        return one;
    }
    let short_of_done = |stage: Option<Stage>| stage.map(|stage| stage.min(Stage::InReview));
    short_of_done(one).max(short_of_done(other))
}

fn describe(stage: Stage) -> String {
    match stage {
        Stage::InProgress => tr!("en cours", "in progress"),
        Stage::InReview => tr!("en revue", "in review"),
        Stage::Done => tr!("terminé", "done"),
    }
}

/// Whether a move that failed is to be tried again now.
fn is_retry_due(made: &TicketMove, now: chrono::DateTime<chrono::Utc>) -> bool {
    (1..TRIES).contains(&made.failures)
        && parse_iso(&made.tried_at).is_none_or(|tried_at| now - tried_at >= TRY_AGAIN_AFTER)
}

impl AgentService {
    /// The brick of a step as its agent is to follow it: it moves the ticket itself only when Atlas
    /// cannot, and nobody does when the master turned it off.
    pub(super) fn step_brick(&self, agent: &AgentRecord, step: &StepRecord) -> Result<Brick> {
        let mut brick = self.brick(&step.brick_id)?;
        if brick.ticket_status.is_some()
            && (!self.is_on_for(TICKETS, agent)? || !self.tickets_atlas_moves(agent)?.is_empty())
        {
            brick.ticket_status = None;
        }
        Ok(brick)
    }

    fn tickets_atlas_moves(&self, agent: &AgentRecord) -> Result<Vec<String>> {
        let mut tickets = Vec::new();
        for url in self.tickets_of(agent)? {
            if self.tracker_of(&url, agent)?.is_some() {
                tickets.push(url);
            }
        }
        Ok(tickets)
    }

    /// The links of the tickets an agent works on: those its task came from, else the one of Jira
    /// its reference names.
    fn tickets_of(&self, agent: &AgentRecord) -> Result<Vec<String>> {
        if let Some(channel) = &agent.channel {
            let tasks = self.store().tasks_of_channel(&channel.id)?.into_iter();
            let urls: Vec<String> = tasks
                .filter(|task| Some(&agent.created_at) >= task.content.started_at.as_ref())
                .flat_map(|task| task.content.origins)
                .filter_map(|origin| origin.url)
                .collect();
            if !urls.is_empty() {
                return Ok(urls);
            }
        }
        let connections = self.jira_connections()?;
        let mut links: Vec<String> = connections
            .list()
            .iter()
            .filter_map(|connection| connection.link_of(&agent.ticket_ref))
            .collect();
        if links.len() > 1 {
            // Two sites may both have a SHOP-12: only one the master was assigned tells which.
            let mut known = Vec::new();
            for link in links {
                if self.store().has_task_from(&link)? {
                    known.push(link);
                }
            }
            links = known;
        }
        Ok(if links.len() == 1 { links } else { Vec::new() })
    }

    /// Where the ticket behind a link is moved, none for one Atlas has no hand on. A session may
    /// have written the link: only the host the agent already works with is trusted with an account.
    fn tracker_of(&self, url: &str, agent: &AgentRecord) -> Result<Option<Tracker>> {
        if let Some((connection, key)) = self.jira_connections()?.issue_of(url) {
            return Ok(Some(Tracker::Jira(connection, key)));
        }
        let Some(issue) = parse_issue_url(url) else {
            return Ok(None);
        };
        let accounts = self.forge_accounts()?;
        let is_known = self.remotes_of(agent).iter().any(|remote| {
            accounts
                .project_of(remote)
                .is_some_and(|project| project.host == issue.project.host && project.forge == issue.project.forge)
        });
        Ok(is_known.then_some(Tracker::Forge(issue)))
    }

    /// Whether the work of an agent makes its ticket move: a review of the work of someone else
    /// does not.
    fn is_delivering(&self, agent: &AgentRecord) -> bool {
        agent.steps.iter().any(|step| {
            step.state != StepState::Skipped
                && self
                    .brick(&step.brick_id)
                    .is_ok_and(|brick| brick.ticket_status.is_some())
        })
    }

    /// The stage the work of an agent brings its ticket to, none before it starts.
    fn stage_reached(&self, agent: &AgentRecord) -> Result<Option<Stage>> {
        let stages = agent.steps.iter().filter_map(|step| {
            let stage = Stage::from(self.brick(&step.brick_id).ok()?.ticket_status?);
            match step.state {
                StepState::Done | StepState::External => Some(stage),
                // The merge request opens during the step: the review has not started yet.
                StepState::Current => Some(Stage::InProgress),
                StepState::Upcoming | StepState::Skipped => None,
            }
        });
        let reached = stages.max();
        let is_merged = agent.status == AgentStatus::Done
            && !agent.merge_requests.is_empty()
            && agent
                .merge_requests
                .iter()
                .all(|merge_request| merge_request.state == Some(MergeRequestState::Merged));
        if reached != Some(Stage::InReview) || !is_merged {
            return Ok(reached);
        }
        let has_more_to_come = match &agent.channel {
            Some(channel) => !self.launches_of(&channel.id)?.is_empty(),
            None => false,
        };
        Ok(Some(if has_more_to_come { Stage::InReview } else { Stage::Done }))
    }

    /// Brings the tickets to where the work on them stands.
    pub async fn advance_tickets(&self) -> Result<()> {
        let mut wanted: BTreeMap<String, (Option<Stage>, AgentRecord)> = BTreeMap::new();
        for agent in self.store().list_agents(false)? {
            if !self.is_delivering(&agent) || !self.is_on_for(TICKETS, &agent)? {
                continue;
            }
            let stage = self.stage_reached(&agent)?;
            for url in self.tickets_of(&agent)? {
                match wanted.get_mut(&url) {
                    Some((shared, _)) => *shared = together(*shared, stage),
                    None => drop(wanted.insert(url, (stage, agent.clone()))),
                }
            }
        }
        for (url, (stage, agent)) in wanted {
            if let Some(stage) = stage {
                self.advance_ticket(&url, stage, &agent).await?;
            }
        }
        Ok(())
    }

    async fn advance_ticket(&self, url: &str, stage: Stage, agent: &AgentRecord) -> Result<()> {
        let before = self.store().ticket_move(url)?;
        if let Some(before) = &before
            && (before.stage > stage || (before.stage == stage && !is_retry_due(before, self.now())))
        {
            return Ok(());
        }
        let settled = |status: Option<String>, failures: u32| TicketMove {
            stage,
            status,
            failures,
            tried_at: iso(self.now()),
        };
        if before.is_none() && stage == Stage::Done {
            // Work over before Atlas followed its ticket: what became of it since is not known.
            return self.store().save_ticket_move(url, &settled(None, 0));
        }
        let Some(tracker) = self.tracker_of(url, agent)? else {
            return Ok(());
        };
        let ticket = tracker.ticket();
        let last = before.as_ref().and_then(|before| before.status.clone());
        let given = last.clone();
        let moved = match tracker {
            Tracker::Jira(connection, key) => blocking(move || connection.advance(&key, stage, given.as_deref()))
                .await?
                .map_err(|error| error.to_string()),
            Tracker::Forge(issue) => self.0.deps.forge.advance_issue(issue, stage, given).await,
        };
        let (words, made) = match moved {
            Ok(None) => (None, settled(last, 0)),
            Ok(Some(status)) => (
                Some(tr!(
                    "Le ticket {ticket} est passé à \"{status}\".",
                    "The ticket {ticket} moved to \"{status}\"."
                )),
                settled(Some(status), 0),
            ),
            Err(error) => {
                tracing::warn!("{url}: {error}");
                let failures = before.map_or(0, |before| if before.stage == stage { before.failures } else { 0 }) + 1;
                let stage = describe(stage);
                let words = (failures == TRIES).then(|| {
                    tr!(
                        "Je n'ai pas pu passer le ticket {ticket} en \"{stage}\", à vous de le faire : {error}",
                        "I could not move the ticket {ticket} to \"{stage}\", it is up to you: {error}"
                    )
                });
                (words, settled(last, failures))
            }
        };
        self.store().save_ticket_move(url, &made)?;
        if let Some(words) = words {
            let extras = MessageExtras {
                kind: Some(MessageKind::Notice),
                channel_id: agent.channel.as_ref().map(|channel| channel.id.clone()),
                ..MessageExtras::default()
            };
            self.post_message(&words, None, extras)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use atlas_link::settings::OFF;

    use super::*;
    use crate::contract::{CreateAgentInput, SettingInput, SettingScope, TaskAuthor, TaskOrigin, TaskState};
    use crate::service::tasks::new_content;
    use crate::testing::{Env, git, planned, reading};

    const TICKET: &str = "https://github.com/team/shop/issues/12";

    /// An agent at work on a task that came from `url`.
    async fn agent_on(env: &Env, url: &str) -> AgentRecord {
        let remote = "git@github.com:team/shop.git";
        git(Path::new(&env.repo_path()), &["remote", "add", "origin", remote]);
        let origin = TaskOrigin {
            author: TaskAuthor::External,
            label: Some("GitHub, team/shop#12".to_owned()),
            url: Some(url.to_owned()),
        };
        let content = new_content("Total du panier".to_owned(), origin);
        let task = env
            .store
            .add_task(TaskState::Proposed, Some(&env.repo_path()), &content)
            .expect("task");
        let message = env.service.start_task(task, None).expect("start");
        let agent = env
            .launch(CreateAgentInput {
                channel_id: message.channel_id,
                steps: Some(planned(&["qualification", "implementation", "review", "ship"])),
                ..env.launch_input()
            })
            .await;
        env.walk_to(&agent.id, "implementation").await;
        agent
    }

    #[test]
    fn holds_a_shared_ticket_until_every_agent_is_done() {
        use Stage::{Done, InProgress, InReview};
        for (one, other, both) in [
            (Some(Done), Some(Done), Some(Done)),
            (Some(Done), Some(InProgress), Some(InReview)),
            (Some(Done), None, Some(InReview)),
            (Some(InProgress), None, Some(InProgress)),
            (None, None, None),
        ] {
            assert_eq!(together(one, other), both);
            assert_eq!(together(other, one), both);
        }
    }

    #[tokio::test]
    async fn moves_the_ticket_of_a_task_with_the_work_and_closes_it_once_merged() {
        let env = Env::new();
        let agent = agent_on(&env, TICKET).await;
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(
            !brief.contains("ticketStatus"),
            "Atlas moves it, not the agent: {brief}"
        );
        let stages = || {
            env.forge
                .advanced()
                .into_iter()
                .map(|(_, stage)| stage)
                .collect::<Vec<_>>()
        };
        for _ in 0..2 {
            env.service.advance_tickets().await.expect("advance");
        }
        assert_eq!(stages(), [Stage::InProgress]);
        env.close_step(&agent.id).await;
        env.close_step(&agent.id).await;
        env.service.advance_tickets().await.expect("advance");
        assert_eq!(stages(), [Stage::InProgress], "not in review before the MR is open");
        env.close_step(&agent.id).await;
        env.service.advance_tickets().await.expect("advance");
        assert_eq!(stages(), [Stage::InProgress, Stage::InReview]);

        let url = env.agent(&agent.id).merge_requests[0].url.clone();
        env.store
            .save_reading(
                &agent.id,
                &url,
                &Ok(crate::forge::ForgeReading {
                    state: MergeRequestState::Merged,
                    ..reading()
                }),
            )
            .expect("merged");
        env.service.advance_tasks().await.expect("tasks");
        env.service.advance_tickets().await.expect("advance");
        assert_eq!(stages(), [Stage::InProgress, Stage::InReview, Stage::Done]);
        assert_eq!(env.forge.advanced()[0].0, "team/shop#12");
    }

    #[tokio::test]
    async fn tries_a_forge_that_fails_again_then_tells_the_master_once() {
        let env = Env::new();
        agent_on(&env, TICKET).await;
        env.forge.fail_with(Some("down".to_owned()));
        let told = || {
            let messages = env.messages().into_iter();
            messages.filter(|message| message.text.contains("team/shop#12")).count()
        };
        env.service.advance_tickets().await.expect("advance");
        env.service.advance_tickets().await.expect("advance");
        assert_eq!((env.forge.advanced().len(), told()), (1, 0), "not again at once");
        for _ in 0..4 {
            env.clock.advance_minutes(6);
            env.service.advance_tickets().await.expect("advance");
        }
        assert_eq!((env.forge.advanced().len(), told()), (3, 1));
    }

    #[tokio::test]
    async fn leaves_a_ticket_of_another_host_to_the_agent_and_every_ticket_when_turned_off() {
        let env = Env::new();
        let agent = agent_on(&env, "https://example.com/team/shop/issues/12").await;
        env.service.advance_tickets().await.expect("advance");
        assert!(env.forge.advanced().is_empty());
        let asks = || {
            env.service
                .next_step(&agent.id)
                .expect("brief")
                .contains("ticketStatus")
        };
        assert!(asks());
        env.service
            .set_setting(&SettingInput {
                key: TICKETS.to_owned(),
                value: Some(OFF.to_owned()),
                scope: SettingScope::Everywhere,
            })
            .expect("setting");
        assert!(!asks());
    }

    #[tokio::test]
    async fn does_not_touch_the_ticket_of_work_that_was_over_before() {
        let env = Env::new();
        let agent = agent_on(&env, TICKET).await;
        for _ in 0..3 {
            env.close_step(&agent.id).await;
        }
        let url = env.agent(&agent.id).merge_requests[0].url.clone();
        env.store
            .save_reading(
                &agent.id,
                &url,
                &Ok(crate::forge::ForgeReading {
                    state: MergeRequestState::Merged,
                    ..reading()
                }),
            )
            .expect("merged");
        for _ in 0..2 {
            env.service.advance_tickets().await.expect("advance");
        }
        assert!(env.forge.advanced().is_empty());
    }
}
