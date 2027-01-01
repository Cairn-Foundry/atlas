// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The merge requests of others given to the user: each gets a channel and a review as soon as it
//! is seen, and another review when something is pushed on it. The report stays in Atlas.

use atlas_link::settings::{FEEDBACK, REVIEWER, REVIEWS};
use chrono::Duration;

use crate::clock::{iso, parse_iso};
use crate::contract::{
    AgentStatus, AssignedView, CreateAgentInput, DeliveryRef, MergeRequestState, MessageAction, MessageTopic,
    PlannedStep, ProjectView, ReviewProgress, is_unmerged,
};
use crate::error::{Error, Result, refuse};
use crate::forge::{AssignedMergeRequest, parse_merge_request_url};
use crate::language::tr;
use crate::store::{
    AgentRecord, Assignment, ChannelPatch, DeliveryContent, MergeRequestRecord, MessageExtras, StepRecord,
};

use super::own_reviews::is_review_outdated;
use super::{AgentService, Event};

pub(super) const REVIEW_BRICK: &str = "review-assigned";
/// The review whose findings are posted on the forge.
const POSTED_REVIEW_BRICK: &str = "review-mr";
/// The field of its report that names the commit it read.
const COMMIT_FIELD: &str = "commit";
/// A merge request nobody touched for longer is not news: the first look at a project would start a
/// review of each one left behind.
const NEWS_DAYS: i64 = 30;
/// How long a merge request must stay as it is before it is reviewed again: pushes come in bursts.
const SETTLED_MINUTES: i64 = 10;

/// The setting that lets Atlas review what the user was given, by what is expected of him.
fn setting_of(is_reviewer: bool) -> &'static str {
    if is_reviewer { REVIEWER } else { REVIEWS }
}

fn planned_review() -> Vec<PlannedStep> {
    vec![PlannedStep::from(REVIEW_BRICK.to_owned())]
}

/// The commit the last review of the agent says it read.
pub(super) fn read_commit(agent: &AgentRecord) -> Option<&str> {
    let mut steps = agent.steps.iter().rev();
    steps
        .find_map(|step| step.output.as_ref()?.get(COMMIT_FIELD))
        .map(|sha| sha.trim())
}

/// Where the review of a merge request stands, none when it is the work of an agent.
pub(super) fn assigned_view(
    agent: &AgentRecord,
    merge_request: &MergeRequestRecord,
    content: &DeliveryContent,
) -> Option<AssignedView> {
    let assignment = content.assignment.as_ref()?;
    // A push that came between the last look at the forge and the review is in the report already.
    let read_sha = read_commit(agent);
    let is_outdated = merge_request
        .head_sha
        .as_ref()
        .is_some_and(|head| *head != assignment.reviewed_sha && read_sha.is_none_or(|sha| sha != head));
    let review = if agent.status != AgentStatus::Done {
        ReviewProgress::UnderWay
    } else if is_outdated {
        ReviewProgress::Outdated
    } else {
        ReviewProgress::UpToDate
    };
    let answered = content.answered.as_ref();
    let is_last = |sha: &str| merge_request.head_sha.as_deref() == Some(sha);
    Some(AssignedView {
        author: assignment.author.clone(),
        review,
        verdict: answered.filter(|(sha, _)| is_last(sha)).map(|(_, verdict)| *verdict),
        is_published: content.published_sha.as_deref().is_some_and(is_last),
    })
}

impl AgentService {
    /// Looks for the merge requests that concern the user: those he was given are reviewed, and
    /// the feedback of those he opened himself becomes tasks.
    pub async fn poll_project_merge_requests(&self) -> Result<()> {
        let _alone = self.0.assigning.lock().await;
        // Disabled, the brick turns the reviews off as the setting does.
        let can_review = self.brick(REVIEW_BRICK).is_ok_and(|brick| !brick.is_disabled);
        let accounts = self.forge_accounts()?;
        for project in self.projects().views().await? {
            let is_on = |setting| self.is_on_in(setting, Some(&project.path));
            let is_reviewed = |is_reviewer| Ok::<_, Error>(can_review && is_on(setting_of(is_reviewer))?);
            if !is_reviewed(true)? && !is_reviewed(false)? && !is_on(FEEDBACK)? {
                continue;
            }
            let Some(source) = project.remote_url.as_deref().and_then(|url| accounts.project_of(url)) else {
                continue;
            };
            let found = self.0.deps.forge.assigned(source.clone()).await;
            let found = self.note_forge_answer(&source, found)?.unwrap_or_default();
            self.propose_feedback_tasks(&project, &found).await?;
            for merge_request in found.iter().filter(|found| found.is_reviewer || found.is_assignee) {
                if !is_reviewed(merge_request.is_reviewer)? || !self.is_new_assignment(merge_request)? {
                    continue;
                }
                // The others wait for the next look.
                if !self.may_review()? {
                    break;
                }
                if let Err(error) = self.review_assigned(&project, merge_request).await {
                    tracing::warn!("{} : {error}", merge_request.url);
                }
            }
        }
        Ok(())
    }

    pub(super) fn may_review(&self) -> Result<bool> {
        Ok(self.has_quota()? && self.has_room()?)
    }

    pub(super) fn is_recent(&self, merge_request: &AssignedMergeRequest) -> bool {
        parse_iso(&merge_request.updated_at).is_some_and(|updated| self.now() - updated <= Duration::days(NEWS_DAYS))
    }

    /// Whether no agent ever followed it, those the user archived included.
    fn is_new_assignment(&self, merge_request: &AssignedMergeRequest) -> Result<bool> {
        if !self.is_recent(merge_request) || parse_merge_request_url(&merge_request.url).is_none() {
            return Ok(false);
        }
        let agents = self.store().list_agents(true)?;
        let mut followed = agents.iter().flat_map(|agent| &agent.merge_requests);
        Ok(!followed.any(|followed| followed.url == merge_request.url))
    }

    async fn review_assigned(&self, project: &ProjectView, merge_request: &AssignedMergeRequest) -> Result<()> {
        // Without the title of the merge request: it is written by others, and the main session
        // reads the names of the channels.
        let title = tr!("Review de {}", "Review of {}", merge_request.reference);
        let channel = self.create_channel(&title, false, Some(&project.name), None)?;
        let origin = ChannelPatch {
            origin: Some(Some(merge_request.label.clone())),
            ..ChannelPatch::default()
        };
        self.store().update_channel(&channel.id, origin)?;
        let launched = self
            .launch(CreateAgentInput {
                ticket_ref: merge_request.reference.clone(),
                title: Some(title),
                repo_path: Some(project.path.clone()),
                mr_url: Some(merge_request.url.clone()),
                channel_id: Some(channel.id.clone()),
                steps: Some(planned_review()),
                reason: Some(if merge_request.is_reviewer {
                    tr!(
                        "Cette MR attend votre review : je la relis.",
                        "This MR waits for your review: I am reviewing it."
                    )
                } else {
                    tr!(
                        "Cette MR vous est attribuée : je la relis.",
                        "This MR is assigned to you: I am reviewing it."
                    )
                }),
                ..CreateAgentInput::default()
            })
            .await;
        let agent = match launched {
            Ok(agent) => agent,
            Err(error) => {
                // Tried again at the next look, which opens a channel of its own.
                self.delete_channel(&channel.id)?;
                return Err(error);
            }
        };
        let content = DeliveryContent {
            assignment: Some(Assignment {
                author: merge_request.author.clone(),
                is_reviewer: merge_request.is_reviewer,
                reviewed_sha: merge_request.head_sha.clone(),
                pushed: None,
            }),
            ..self.store().delivery(&agent.id, &merge_request.url)?
        };
        self.store().save_delivery(&agent.id, &merge_request.url, &content)?;
        self.emit(Event::Deliveries);
        let extras = MessageExtras {
            actions: vec![MessageAction::Channel { channel_id: channel.id }],
            ..MessageExtras::notice(MessageTopic::Review)
        };
        let reference = &merge_request.reference;
        let told = if merge_request.is_reviewer {
            tr!(
                "{reference} attend votre review, je la relis",
                "{reference} waits for your review, I am reviewing it"
            )
        } else {
            tr!(
                "{reference} vous est attribuée, je la relis",
                "{reference} is assigned to you, I am reviewing it"
            )
        };
        self.post_message(&told, None, extras)?;
        Ok(())
    }

    /// Has the merge requests that changed since their review reviewed again, once they settled.
    pub(super) fn renew_reviews(&self) -> Result<()> {
        for agent in self.store().list_agents(false)? {
            for merge_request in &agent.merge_requests {
                self.renew_review(&agent, merge_request)?;
            }
            self.renew_own_review(&agent)?;
        }
        Ok(())
    }

    fn renew_review(&self, agent: &AgentRecord, merge_request: &MergeRequestRecord) -> Result<()> {
        let mut content = self.store().delivery(&agent.id, &merge_request.url)?;
        let Some(assigned) = assigned_view(agent, merge_request, &content) else {
            return Ok(());
        };
        let (Some(assignment), Some(head)) = (&mut content.assignment, &merge_request.head_sha) else {
            return Ok(());
        };
        if assigned.review != ReviewProgress::Outdated || merge_request.state != Some(MergeRequestState::Open) {
            return Ok(());
        }
        let seen_at = assignment
            .pushed
            .as_ref()
            .filter(|(sha, _)| sha == head)
            .and_then(|(_, seen_at)| parse_iso(seen_at));
        let Some(seen_at) = seen_at else {
            assignment.pushed = Some((head.clone(), iso(self.now())));
            return self.store().save_delivery(&agent.id, &merge_request.url, &content);
        };
        let is_settled = self.now() - seen_at >= Duration::minutes(SETTLED_MINUTES);
        let setting = setting_of(assignment.is_reviewer);
        if !is_settled || !self.is_on_for(setting, agent)? || !self.may_review()? {
            return Ok(());
        }
        if let Err(error) = self.review_again(agent, &merge_request.url, head) {
            tracing::warn!("{} : {error}", merge_request.url);
        }
        Ok(())
    }

    fn review_again(&self, agent: &AgentRecord, url: &str, head: &str) -> Result<()> {
        let reason = tr!(
            "La MR a changé depuis ma dernière review : je relis ce qui est nouveau.",
            "The MR changed since my last review: I am reading what is new."
        );
        // Written first: a review that cannot start tells the user, and is not tried again by itself.
        let mut content = self.store().delivery(&agent.id, url)?;
        if let Some(assignment) = &mut content.assignment {
            head.clone_into(&mut assignment.reviewed_sha);
            assignment.pushed = None;
        }
        self.store().save_delivery(&agent.id, url, &content)?;
        self.set_workflow(&agent.id, &planned_review(), &reason)?;
        self.emit(Event::Deliveries);
        Ok(())
    }

    /// The user asks for another review, without waiting for the merge request to settle.
    pub fn review_delivery(&self, delivery: &DeliveryRef) -> Result<()> {
        let (agent, merge_request, _) = self.require_delivery(delivery)?;
        let content = self.store().delivery(&agent.id, &merge_request.url)?;
        let Some(assigned) = assigned_view(&agent, &merge_request, &content) else {
            if agent.status == AgentStatus::Done && is_review_outdated(&agent, &merge_request, &content) {
                return self.review_own_again(&agent);
            }
            refuse!(
                "cette MR est celle d'un agent : demandez-lui un changement",
                "this MR is the work of an agent: ask it for a change"
            );
        };
        if assigned.review == ReviewProgress::UnderWay {
            refuse!("la review est déjà en cours", "the review is already under way");
        }
        let head = merge_request.head_sha.unwrap_or_default();
        self.review_again(&agent, &merge_request.url, &head)
    }

    /// Whether one of the agents follows a merge request given to the user that is still open.
    pub(super) fn is_following_assigned(&self, agents: &[AgentRecord]) -> Result<bool> {
        for agent in agents {
            let has_open = agent
                .merge_requests
                .iter()
                .any(|merge_request| is_unmerged(merge_request.state));
            if has_open && self.is_reviewing_assigned(agent)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the agent only reviews merge requests it did not write, given to the user or named by him.
    pub(super) fn is_reviewing(&self, agent: &AgentRecord) -> Result<bool> {
        let is_reviewer = |step: &StepRecord| [REVIEW_BRICK, POSTED_REVIEW_BRICK].contains(&step.brick_id.as_str());
        // Those of a forge Atlas does not read are not among the deliveries.
        let has_readable = agent
            .merge_requests
            .iter()
            .any(|reviewed| parse_merge_request_url(&reviewed.url).is_some());
        let has_reviewed = has_readable && agent.steps.iter().any(is_reviewer);
        Ok(has_reviewed || self.is_reviewing_assigned(agent)?)
    }

    /// Whether a merge request the agent reviewed has the answer of the user on its last commit, or
    /// the findings of the review itself: nothing is left to do before its author moves.
    pub(super) fn is_for_its_author(&self, agent: &AgentRecord, merge_request: &MergeRequestRecord) -> Result<bool> {
        if !self.is_reviewing(agent)? {
            return Ok(false);
        }
        let content = self.store().delivery(&agent.id, &merge_request.url)?;
        let last = agent.steps.iter().rev().find(|step| step.is_finished());
        let answered_sha = content.answered.as_ref().map(|(sha, _)| sha);
        let is_last = |sha: Option<&String>| sha.is_some() && sha == merge_request.head_sha.as_ref();
        Ok(last.is_some_and(|step| step.brick_id == POSTED_REVIEW_BRICK)
            || is_last(content.approved_sha.as_ref().filter(|_| !content.is_approved_by_atlas))
            || is_last(answered_sha))
    }

    /// Whether the agent reviews a merge request given to the user.
    pub(super) fn is_reviewing_assigned(&self, agent: &AgentRecord) -> Result<bool> {
        for merge_request in &agent.merge_requests {
            let content = self.store().delivery(&agent.id, &merge_request.url)?;
            if content.assignment.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::contract::{
        ChannelState, DeliveryView, MessageKind, RepoInput, SettingInput, SettingScope, Verdict, VerdictInput,
    };
    use crate::forge::{Changes, ForgeReading};
    use crate::testing::{Env, git, reading, refusal, settle};
    use atlas_link::settings::OFF;

    pub(in crate::service) const MR: &str = "https://github.com/team/shop/pull/7";

    pub(in crate::service) fn assigned() -> AssignedMergeRequest {
        AssignedMergeRequest {
            reference: "shop#7".to_owned(),
            label: "GitHub, team/shop#7".to_owned(),
            url: MR.to_owned(),
            author: "jane".to_owned(),
            head_sha: "abc123".to_owned(),
            updated_at: "2026-01-01T09:00:00.000Z".to_owned(),
            is_reviewer: false,
            is_assignee: true,
            is_author: false,
        }
    }

    /// A project on GitHub with one merge request given to the user.
    pub(in crate::service) async fn factory() -> Env {
        let env = Env::new();
        let path = env.repo_path();
        let remote = ["remote", "add", "origin", "git@github.com:team/shop.git"];
        git(&env.repo, &remote);
        let shop = RepoInput {
            name: "shop".to_owned(),
            path,
            ..RepoInput::default()
        };
        env.service.projects().add(shop).await.expect("project");
        let mut given = assigned();
        given.updated_at = iso(env.service.now());
        env.forge.set_assigned(vec![given]);
        env.forge.set(MR, Ok(reading()));
        env.forge
            .set_changes(MR, Changes::of(&[("src/export.rs", "@@ -1 +1 @@\n-a\n+b")]));
        env
    }

    fn shown(env: &Env) -> DeliveryView {
        let mut views = env.service.delivery_views().expect("views");
        assert_eq!(views.len(), 1);
        views.remove(0)
    }

    fn channel_state(env: &Env) -> ChannelState {
        env.service.channel_views(false).expect("channels").remove(0).state
    }

    fn progress(env: &Env) -> ReviewProgress {
        shown(env).assigned.expect("assigned").review
    }

    /// Looks at the forge, then has the only agent hand its report.
    async fn reviewed(env: &Env) -> DeliveryRef {
        env.service.poll_project_merge_requests().await.expect("reviews");
        env.service.poll_merge_requests().await.expect("poll");
        let view = shown(env);
        env.close_step(&view.agent_id).await;
        DeliveryRef {
            agent_id: view.agent_id,
            url: view.url,
            head_sha: view.head_sha,
        }
    }

    async fn push(env: &Env, sha: &str) {
        let pushed = ForgeReading {
            head_sha: sha.to_owned(),
            ..reading()
        };
        env.forge.set(MR, Ok(pushed));
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
    }

    #[tokio::test]
    async fn looks_at_the_forges_at_once_when_the_user_asks_and_reviews_nothing_twice() {
        let env = factory().await;
        let (first, second) = tokio::join!(env.service.refresh_deliveries(), env.service.refresh_deliveries());
        first.expect("refresh");
        second.expect("refresh");
        let merged = ForgeReading {
            state: MergeRequestState::Merged,
            ..reading()
        };
        env.service.refresh_deliveries().await.expect("read");
        assert!(shown(&env).assigned.is_some());
        // Read a moment ago: only the user asking makes it due.
        env.forge.set(MR, Ok(merged));
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.service.delivery_views().expect("views").len(), 1);
        env.service.refresh_deliveries().await.expect("refresh");
        assert!(env.service.delivery_views().expect("views").is_empty());
    }

    #[tokio::test]
    async fn sets_the_labels_on_the_forge_and_reads_them_back() {
        let env = factory().await;
        env.service.refresh_deliveries().await.expect("refresh");
        env.service.refresh_deliveries().await.expect("read");
        let view = shown(&env);
        let input = crate::contract::TriageInput {
            delivery: DeliveryRef {
                agent_id: view.agent_id,
                url: view.url,
                head_sha: view.head_sha,
            },
            field: crate::contract::TriageField::Labels,
            names: vec!["bug".to_owned()],
        };
        let triage = env.service.set_triage(input).await.expect("triage");
        assert_eq!(triage.chosen_labels, ["bug"]);
    }

    #[tokio::test]
    async fn reviews_what_the_user_is_given_once_and_files_the_report() {
        let env = factory().await;
        env.service.poll_project_merge_requests().await.expect("reviews");
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(progress(&env), ReviewProgress::UnderWay);
        assert_eq!(shown(&env).findings_state, crate::contract::FindingsState::Renewing);
        // The code and the words of others: each risky action of the session is judged.
        assert_eq!(env.terminals.last().arg("--permission-mode"), Some("auto"));
        // In full: the short name is the skill of ~/.claude, out of reach of a confined session.
        let command = format!("/atlas:deep-review {MR}");
        assert!(env.terminals.last().prompt().starts_with(&command));

        let delivery = reviewed(&env).await;
        assert_eq!(env.terminals.count(), 1);
        let view = shown(&env);
        assert_eq!(progress(&env), ReviewProgress::UpToDate);
        assert_eq!((view.blocker, view.approval), (None, None));
        let detail = env.service.delivery_detail(&delivery).await.expect("detail");
        let texts: Vec<_> = detail.sections.iter().map(|section| section.text.as_str()).collect();
        assert!(texts.contains(&"findings de review-assigned"), "{texts:?}");
    }

    #[tokio::test]
    async fn tells_a_review_is_ready_and_not_that_an_agent_delivered() {
        let env = factory().await;
        reviewed(&env).await;
        let told = env.card_of(MessageKind::Delivered);
        assert_eq!(told.merge_requests, [MR]);
        assert!(env.last_message().actions.contains(&MessageAction::Deliveries));

        // The same for a merge request the user named himself.
        let env = factory().await;
        let input = CreateAgentInput {
            steps: Some(vec![PlannedStep::from(POSTED_REVIEW_BRICK.to_owned())]),
            mr_url: Some(MR.to_owned()),
            ..env.launch_input()
        };
        let agent = env.launch(input).await;
        env.close_step(&agent.id).await;
        assert_eq!(env.card_of(MessageKind::Delivered).merge_requests, [MR]);
        assert!(env.last_message().actions.contains(&MessageAction::Deliveries));
    }

    #[tokio::test]
    async fn reviews_again_once_the_pushes_settle() {
        let env = factory().await;
        reviewed(&env).await;
        push(&env, "def456").await;
        assert_eq!(progress(&env), ReviewProgress::Outdated);
        assert!(shown(&env).blocker.is_some());
        push(&env, "fed789").await;
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.terminals.count(), 1);

        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        settle().await;
        assert_eq!(env.terminals.count(), 2);
        let agent = shown(&env).agent_id;
        assert_eq!(env.path(&agent), ["review-assigned:done", "review-assigned:current"]);
        // The next review starts from what the previous one said.
        let brief = env.service.next_step(&agent).expect("brief");
        assert!(brief.contains("commit: commit de review-assigned"), "{brief}");
        env.close_step(&agent).await;
        env.clock.advance_minutes(30);
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!((env.terminals.count(), progress(&env)), (2, ReviewProgress::UpToDate));
    }

    #[tokio::test]
    async fn does_not_review_again_a_push_the_report_already_covers() {
        let env = factory().await;
        env.service.poll_project_merge_requests().await.expect("reviews");
        env.service.poll_merge_requests().await.expect("poll");
        let agent = shown(&env).agent_id;
        let report = env.fields_for(REVIEW_BRICK, &[(COMMIT_FIELD, "def456")]);
        env.service.complete_step(&agent, report).await.expect("report");
        push(&env, "def456").await;
        assert_eq!(progress(&env), ReviewProgress::UpToDate);
        push(&env, "fed789").await;
        assert_eq!(progress(&env), ReviewProgress::Outdated);
    }

    #[tokio::test]
    async fn reviews_again_at_the_request_of_the_user() {
        let env = factory().await;
        env.service.poll_project_merge_requests().await.expect("reviews");
        env.service.poll_merge_requests().await.expect("poll");
        let delivery = DeliveryRef {
            agent_id: shown(&env).agent_id,
            url: MR.to_owned(),
            head_sha: None,
        };
        assert!(refusal(env.service.review_delivery(&delivery)).contains("en cours"));
        env.close_step(&delivery.agent_id).await;
        env.service.review_delivery(&delivery).expect("again");
        assert_eq!(progress(&env), ReviewProgress::UnderWay);
    }

    #[tokio::test]
    async fn leaves_alone_the_old_ones_and_everything_once_turned_off() {
        let env = factory().await;
        env.clock.advance_minutes(60 * 24 * 40);
        env.service.poll_project_merge_requests().await.expect("reviews");
        assert_eq!(env.terminals.count(), 0);

        let env = factory().await;
        let input = SettingInput {
            key: REVIEWS.to_owned(),
            value: Some(OFF.to_owned()),
            scope: SettingScope::Everywhere,
        };
        env.service.set_setting(&input).expect("setting");
        env.service.poll_project_merge_requests().await.expect("reviews");
        assert_eq!(env.terminals.count(), 0);

        // A review asked of the user has a setting of its own, still on.
        let asked = AssignedMergeRequest {
            updated_at: iso(env.service.now()),
            is_reviewer: true,
            ..assigned()
        };
        env.forge.set_assigned(vec![asked]);
        env.service.poll_project_merge_requests().await.expect("reviews");
        assert_eq!(env.terminals.count(), 1);
    }

    #[tokio::test]
    async fn publishes_the_findings_once_and_waits_for_the_author_until_he_pushes() {
        let env = factory().await;
        env.service.poll_project_merge_requests().await.expect("reviews");
        env.service.poll_merge_requests().await.expect("poll");
        let view = shown(&env);
        let findings = "- high | src/export.rs:1 | Double envoi | Vu deux fois.";
        let report = env.fields_for(REVIEW_BRICK, &[("findings", findings)]);
        env.service.complete_step(&view.agent_id, report).await.expect("report");
        assert_eq!(shown(&env).blocker, None);

        let input = |text: &str, has_findings| VerdictInput {
            delivery: DeliveryRef {
                agent_id: view.agent_id.clone(),
                url: view.url.clone(),
                head_sha: view.head_sha.clone(),
            },
            verdict: Verdict::Comment,
            text: text.to_owned(),
            has_findings,
        };
        assert!(refusal(env.service.give_verdict(input(" ", false)).await).contains("rien à publier"));
        env.service.give_verdict(input("", true)).await.expect("published");
        let (sha, said) = env.forge.verdicts().remove(0);
        assert_eq!((Some(sha), said.remarks.len()), (view.head_sha.clone(), 1));
        assert!(refusal(env.service.give_verdict(input("", true)).await).contains("déjà publiés"));

        let answered = shown(&env);
        assert_eq!(answered.blocker.as_deref(), Some("attend son auteur"));
        let assigned = answered.assigned.expect("assigned");
        assert_eq!(
            (assigned.verdict, assigned.is_published),
            (Some(Verdict::Comment), true)
        );

        assert_eq!(channel_state(&env), ChannelState::Answered);

        push(&env, "def456").await;
        let assigned = shown(&env).assigned.expect("assigned");
        assert_eq!((assigned.verdict, assigned.is_published), (None, false));
        assert_eq!(channel_state(&env), ChannelState::Ready);
    }

    #[tokio::test]
    async fn has_nothing_left_to_review_once_the_user_approved() {
        let env = factory().await;
        let delivery = reviewed(&env).await;
        assert_eq!(channel_state(&env), ChannelState::Ready);
        env.service.approve_delivery(&delivery, true).await.expect("approve");
        assert_eq!(channel_state(&env), ChannelState::Answered);
    }

    #[tokio::test]
    async fn keeps_the_channel_as_long_as_the_merge_request_is_open() {
        let env = factory().await;
        let delivery = reviewed(&env).await;
        let channel_id = shown(&env).channel_id.expect("channel");
        let is_archived = || {
            let channel = env.store.get_channel(&channel_id).expect("read").expect("channel");
            channel.archived_at.is_some()
        };
        env.clock.advance_minutes(60 * 24 * 20);
        env.service.sweep_channels().expect("sweep");
        assert!(!is_archived());
        env.service.merge_deliveries(&[delivery]).await.expect("merge");
        env.clock.advance_minutes(60 * 24 * 3);
        env.service.sweep_channels().expect("sweep");
        assert!(is_archived());
    }
}
