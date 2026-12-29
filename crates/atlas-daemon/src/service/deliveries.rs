// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The deliveries: the open merge requests of the agents, read and decided on in Atlas.

use atlas_link::settings::APPROVE;

use crate::contract::{
    AgentStatus, ApprovalRecord, DeliveryApproval, DeliveryDetail, DeliveryFileQuery, DeliveryKind, DeliveryRef,
    DeliverySection, DeliveryView, FileText, JobView, MergeRequestState, PipelineState, ReviewProgress, RiskLevel,
    StepState, TriageInput, TriageView,
};
use crate::error::{Result, refuse};
use crate::forge::{MergeRequestRef, parse_merge_request_url};
use crate::language::tr;
use crate::report::{read_findings, risk_note};
use crate::risk::{assess, kind_of, read_level};
use crate::store::{AgentRecord, DeliveryContent, MergeRequestRecord, StepRecord};

use super::reviews::assigned_view;
use super::{AgentService, Event};

/// Merge requests read at the same time when the master asks for all of them.
const READ_TOGETHER: usize = 6;
/// The field a review writes to raise the risk of what it read.
const RISK_FIELD: &str = "risk";

/// What the last finished step that has `field` wrote in it, word for word.
fn last_written<'a>(agent: &'a AgentRecord, field: &str) -> Option<&'a str> {
    let mut finished = agent.steps.iter().rev().filter(|step| step.is_finished());
    finished
        .find_map(|step| step.output.as_ref()?.get(field))
        .map(String::as_str)
}

/// What the last finished step that wrote `field` said in it.
fn last_output<'a>(agent: &'a AgentRecord, field: &str) -> Option<&'a str> {
    last_written(agent, field).filter(|text| !matches!(text.trim(), "" | "none"))
}

fn last_review(agent: &AgentRecord) -> Option<&StepRecord> {
    agent
        .steps
        .iter()
        .rev()
        .find(|step| step.state == StepState::Done && step.findings.is_some() && step.brick_id == "review")
}

/// What must end before a merge request, whose agent is done with it, is merged without a look.
fn blocker(merge_request: &MergeRequestRecord, risk: Option<RiskLevel>) -> Option<String> {
    if risk.is_none() {
        return Some(tr!("pas encore lue", "not read yet"));
    }
    match merge_request.pipeline {
        Some(PipelineState::Running) => return Some(tr!("pipeline en cours", "pipeline running")),
        Some(PipelineState::Failed) => return Some(tr!("pipeline en échec", "pipeline failed")),
        Some(PipelineState::Canceled) => return Some(tr!("pipeline annulée", "pipeline canceled")),
        Some(PipelineState::Success | PipelineState::None) | None => {}
    }
    match merge_request.pending_threads().count() {
        0 => None,
        1 => Some(tr!("un commentaire sans réponse", "one comment without an answer")),
        count => Some(tr!(
            "{count} commentaires sans réponse",
            "{count} comments without an answer"
        )),
    }
}

/// The level that holds: the floor of the rules, raised by the reviewer when it saw worse.
fn risk_of(agent: &AgentRecord, merge_request: &MergeRequestRecord, content: &DeliveryContent) -> Option<RiskLevel> {
    if content.assessed_sha != merge_request.head_sha {
        return None;
    }
    let floor = content.assessment.as_ref()?.level;
    let told = last_output(agent, RISK_FIELD).and_then(read_level);
    Some(told.map_or(floor, |told| told.max(floor)))
}

fn approval_of(merge_request: &MergeRequestRecord, content: &DeliveryContent) -> Option<DeliveryApproval> {
    let head = merge_request.head_sha.as_ref()?;
    if content.approved_sha.as_ref() == Some(head) {
        Some(if content.is_approved_by_atlas {
            DeliveryApproval::Atlas
        } else {
            DeliveryApproval::Master
        })
    } else {
        (content.suggested_sha.as_ref() == Some(head)).then_some(DeliveryApproval::Suggested)
    }
}

impl AgentService {
    pub fn delivery_views(&self) -> Result<Vec<DeliveryView>> {
        let mut views = Vec::new();
        for agent in self.store().list_agents(false)? {
            for merge_request in &agent.merge_requests {
                let state = merge_request.state.filter(|state| !state.is_final());
                if let (Some(state), Some(reference)) = (state, parse_merge_request_url(&merge_request.url)) {
                    views.push(self.delivery_view(&agent, merge_request, state, reference)?);
                }
            }
        }
        // The safest first, and what is not read yet at the end.
        views.sort_by_key(|view| view.risk.map_or((1, RiskLevel::High), |risk| (0, risk)));
        Ok(views)
    }

    fn delivery_view(
        &self,
        agent: &AgentRecord,
        merge_request: &MergeRequestRecord,
        state: MergeRequestState,
        reference: MergeRequestRef,
    ) -> Result<DeliveryView> {
        let content = self.store().delivery(&agent.id, &merge_request.url)?;
        let risk = risk_of(agent, merge_request, &content);
        let assessment = content.assessment.as_ref();
        let mut reasons: Vec<String> = assessment
            .map(|assessment| assessment.reasons.iter().map(|reason| reason.label()).collect())
            .unwrap_or_default();
        if risk > assessment.map(|assessment| assessment.level) {
            reasons.push(tr!("relevé par la review", "raised by the review"));
        }
        let assigned = assigned_view(agent, merge_request, &content);
        Ok(DeliveryView {
            agent_id: agent.id.clone(),
            url: merge_request.url.clone(),
            head_sha: merge_request.head_sha.clone(),
            title: merge_request.title.clone().unwrap_or_else(|| agent.title.clone()),
            project: reference.project,
            channel_id: agent.channel.as_ref().map(|channel| channel.id.clone()),
            state,
            pipeline: merge_request.pipeline.unwrap_or(PipelineState::None),
            kind: content.kind.unwrap_or(DeliveryKind::Other),
            risk,
            reasons,
            added: assessment.map_or(0, |assessment| assessment.added),
            removed: assessment.map_or(0, |assessment| assessment.removed),
            blocker: match assigned.as_ref().map(|assigned| assigned.review) {
                Some(ReviewProgress::UnderWay) => Some(tr!("review en cours", "review under way")),
                Some(ReviewProgress::Outdated) => Some(tr!(
                    "modifiée depuis la dernière review",
                    "changed since the last review"
                )),
                None if self.is_changing(agent) => Some(tr!(
                    "un agent travaille encore dessus",
                    "an agent is still working on it"
                )),
                None if agent.status == AgentStatus::Working => {
                    Some(tr!("attend encore des retours", "still waiting for feedback"))
                }
                Some(ReviewProgress::UpToDate) | None => blocker(merge_request, risk),
            },
            approval: approval_of(merge_request, &content),
            is_environment_open: self.is_environment_open(&agent.id),
            assigned,
        })
    }

    /// Whether the agent may still push: at work, and not only watching its merge requests.
    fn is_changing(&self, agent: &AgentRecord) -> bool {
        agent.status == AgentStatus::Working
            && (self.has_live_session(&agent.id) || !self.is_awaiting_merge_requests(agent))
    }

    /// Reads what a merge request changes, once for each commit pushed on it.
    pub(super) async fn assess_delivery(&self, agent_id: &str, url: &str) -> Result<()> {
        let agent = self.store().require_agent(agent_id)?;
        let Some(merge_request) = agent.merge_requests.iter().find(|candidate| candidate.url == url) else {
            return Ok(());
        };
        let is_open = merge_request.state.is_some_and(|state| !state.is_final());
        let (true, Some(head), Some(reference)) =
            (is_open, merge_request.head_sha.clone(), parse_merge_request_url(url))
        else {
            return Ok(());
        };
        if self.store().delivery(agent_id, url)?.assessed_sha.as_ref() != Some(&head) {
            match self.0.deps.forge.changes(reference).await {
                Ok(changes) => {
                    let title = merge_request.title.as_deref().unwrap_or_default();
                    // Read again: the master may have decided meanwhile.
                    let content = DeliveryContent {
                        kind: Some(kind_of(title, &changes.files)),
                        assessment: Some(assess(&changes.files, changes.is_whole)),
                        assessed_sha: Some(head),
                        ..self.store().delivery(agent_id, url)?
                    };
                    self.store().save_delivery(agent_id, url, &content)?;
                    self.emit(Event::Deliveries);
                }
                // Tried again at the next reading; until then the risk is unknown.
                Err(error) => tracing::warn!("{url}: {error}"),
            }
        }
        Ok(())
    }

    /// Approves what Atlas may approve by itself, or notes that it would have while the master has
    /// not turned it on.
    pub(super) fn suggest_approvals(&self) -> Result<()> {
        for view in self.delivery_views()? {
            if view.approval.is_some() || view.blocker.is_some() || view.risk > Some(RiskLevel::Low) {
                continue;
            }
            let agent = self.store().require_agent(&view.agent_id)?;
            // Without a review, only what reads at a glance.
            let is_reviewed = match last_review(&agent) {
                Some(review) => review.findings == Some(0),
                None => view.risk == Some(RiskLevel::VeryLow),
            };
            if !is_reviewed || self.is_agent_from_outside(&agent)? {
                continue;
            }
            let mut content = self.store().delivery(&view.agent_id, &view.url)?;
            content.suggested_sha.clone_from(&content.assessed_sha);
            if self.is_on_for(APPROVE, &agent)? {
                content.approved_sha.clone_from(&content.assessed_sha);
                content.is_approved_by_atlas = true;
            }
            self.store().save_delivery(&view.agent_id, &view.url, &content)?;
            self.emit(Event::Deliveries);
        }
        Ok(())
    }

    pub(super) fn require_delivery(
        &self,
        delivery: &DeliveryRef,
    ) -> Result<(AgentRecord, MergeRequestRecord, MergeRequestRef)> {
        let agent = self.store().require_agent(&delivery.agent_id)?;
        let found = agent
            .merge_requests
            .iter()
            .find(|candidate| candidate.url == delivery.url)
            .cloned();
        match (found, parse_merge_request_url(&delivery.url)) {
            (Some(merge_request), Some(reference)) => Ok((agent, merge_request, reference)),
            _ => refuse!("MR inconnue : {}", "unknown MR: {}", delivery.url),
        }
    }

    /// What the master reads before he decides: what the agent said of its work, and the changes.
    pub async fn delivery_detail(&self, delivery: &DeliveryRef) -> Result<DeliveryDetail> {
        let (agent, merge_request, reference) = self.require_delivery(delivery)?;
        let findings = last_written(&agent, "findings").and_then(read_findings);
        let report = tr!("Rapport de la review", "Report of the review");
        let sections = [
            ("done", tr!("Ce qui change", "What changes"), true),
            ("summary", tr!("Ce qui change", "What changes"), true),
            // Whole among the details as well: nothing of it is lost by telling the findings apart.
            ("findings", report, findings.is_none()),
            ("result", tr!("Résultat", "Result"), false),
            ("criteria", tr!("Critères", "Criteria"), false),
            ("checks", tr!("Vérifié", "Checked"), false),
            (
                "closed",
                tr!("Depuis la review précédente", "Since the previous review"),
                false,
            ),
        ];
        let sections = sections
            .into_iter()
            .filter_map(|(field, title, is_main)| {
                let text = last_output(&agent, field)?.to_owned();
                Some(DeliverySection { title, text, is_main })
            })
            .collect();
        let (changes, environment) = tokio::join!(
            self.0.deps.forge.changes(reference),
            self.environment_of(&agent, &merge_request, delivery)
        );
        match changes {
            Ok(changes) => Ok(DeliveryDetail {
                sections,
                findings,
                risk_note: last_output(&agent, RISK_FIELD).and_then(risk_note),
                captures: self.capture_views(&agent.id)?,
                environment: environment?,
                files: changes.files,
            }),
            Err(error) => refuse!("changements illisibles : {error}", "unreadable changes: {error}"),
        }
    }

    /// The jobs of the last commit of a delivery, asked of the forge at each call.
    pub async fn delivery_jobs(&self, delivery: &DeliveryRef) -> Result<Vec<JobView>> {
        let (_, merge_request, reference) = self.require_delivery(delivery)?;
        let Some(head) = merge_request.head_sha else {
            return Ok(Vec::new());
        };
        match self.0.deps.forge.jobs(reference, head).await {
            Ok(jobs) => Ok(jobs),
            Err(error) => refuse!("pipeline illisible : {error}", "unreadable pipeline: {error}"),
        }
    }

    /// A file of a delivery as its last commit leaves it.
    pub async fn delivery_file(&self, query: DeliveryFileQuery) -> Result<FileText> {
        let delivery = DeliveryRef {
            agent_id: query.agent_id,
            url: query.url,
            head_sha: None,
        };
        let (_, merge_request, reference) = self.require_delivery(&delivery)?;
        let Some(head) = merge_request.head_sha else {
            refuse!("cette MR n'a pas encore été lue", "this MR was not read yet");
        };
        match self.0.deps.forge.file(reference, head, query.path).await {
            Ok(text) => Ok(FileText { text }),
            Err(error) => refuse!("fichier illisible : {error}", "unreadable file: {error}"),
        }
    }

    /// Who a delivery is given to on its forge, and its labels.
    pub async fn triage(&self, delivery: &DeliveryRef) -> Result<TriageView> {
        let (_, _, reference) = self.require_delivery(delivery)?;
        match self.0.deps.forge.triage(reference).await {
            Ok(triage) => Ok(triage),
            Err(error) => refuse!("MR illisible : {error}", "unreadable MR: {error}"),
        }
    }

    /// The master sets who a delivery is given to, or its labels, on its forge. Answers what the
    /// forge then has: it may keep one assignee out of several.
    pub async fn set_triage(&self, input: TriageInput) -> Result<TriageView> {
        let (_, _, reference) = self.require_delivery(&input.delivery)?;
        if let Err(error) = self.0.deps.forge.set_triage(reference, input.field, input.names).await {
            refuse!("la forge a refusé : {error}", "the forge refused: {error}");
        }
        self.triage(&input.delivery).await
    }

    /// Reads every open merge request again, then looks for those given to the master meanwhile.
    pub async fn refresh_deliveries(&self) -> Result<()> {
        let mut open = Vec::new();
        for agent in self.store().list_agents(false)? {
            for merge_request in &agent.merge_requests {
                if merge_request.state.is_none_or(|state| !state.is_final()) {
                    open.push((agent.clone(), merge_request.clone()));
                }
            }
        }
        for batch in open.chunks(READ_TOGETHER) {
            let mut readings = tokio::task::JoinSet::new();
            for (agent, merge_request) in batch {
                let (service, agent, merge_request) = (self.clone(), agent.clone(), merge_request.clone());
                readings.spawn(async move { service.read_merge_request(&agent, &merge_request).await });
            }
            for outcome in readings.join_all().await {
                outcome?;
            }
        }
        self.poll_assigned_reviews().await
    }

    /// The master approves, or takes his approval back. It stays in Atlas.
    pub fn approve_delivery(&self, delivery: &DeliveryRef, is_approved: bool) -> Result<()> {
        let (_, merge_request, _) = self.require_delivery(delivery)?;
        let mut content = self.store().delivery(&delivery.agent_id, &delivery.url)?;
        let head = &merge_request.head_sha;
        if is_approved && (head.is_none() || *head != content.assessed_sha || *head != delivery.head_sha) {
            refuse!(
                "cette MR vient de changer : relisez-la d'abord",
                "this MR has just changed: read it again first"
            );
        }
        content.approved_sha = merge_request.head_sha.filter(|_| is_approved);
        content.is_approved_by_atlas = false;
        decide(&mut content, is_approved);
        self.store()
            .save_delivery(&delivery.agent_id, &delivery.url, &content)?;
        self.emit(Event::Deliveries);
        Ok(())
    }

    /// Sends the agent back to work on what the master wants changed.
    pub fn change_delivery(&self, delivery: &DeliveryRef, text: &str) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            refuse!("dites ce qui doit changer", "say what must change");
        }
        self.require_delivery(delivery)?;
        if self
            .store()
            .delivery(&delivery.agent_id, &delivery.url)?
            .assignment
            .is_some()
        {
            refuse!(
                "cette MR vous est attribuée : c'est à son auteur de la changer",
                "this MR is assigned to you: it is for its author to change it"
            );
        }
        self.send_to_agent(
            &delivery.agent_id,
            &format!(
                "The master read the merge request {} and asks for a change:\n{text}\n\nMake it, commit it and push it on \
                 the same branch. Do not merge.",
                delivery.url
            ),
        )?;
        let mut content = self.store().delivery(&delivery.agent_id, &delivery.url)?;
        content.approved_sha = None;
        decide(&mut content, false);
        self.store()
            .save_delivery(&delivery.agent_id, &delivery.url, &content)?;
        self.emit(Event::Deliveries);
        Ok(())
    }

    /// Merges at the commit Atlas last read, one after the other. A refusal of the forge does not
    /// hold the others back: they are all told at the end.
    pub async fn merge_deliveries(&self, deliveries: &[DeliveryRef]) -> Result<()> {
        let mut refusals = Vec::new();
        for delivery in deliveries {
            if let Err(error) = self.merge_delivery(delivery).await {
                refusals.push(error.to_string());
            }
        }
        if refusals.is_empty() {
            return Ok(());
        }
        let merged = deliveries.len() - refusals.len();
        if merged == 0 {
            refuse!("{}", "{}", refusals.join(" ; "));
        }
        refuse!(
            "{merged} mergées, {} refusées : {}",
            "{merged} merged, {} refused: {}",
            refusals.len(),
            refusals.join(" ; ")
        );
    }

    async fn merge_delivery(&self, delivery: &DeliveryRef) -> Result<()> {
        let (agent, merge_request, reference) = self.require_delivery(delivery)?;
        let title = merge_request.title.clone().unwrap_or_else(|| agent.title.clone());
        if self.is_changing(&agent) {
            refuse!(
                "{title} : un agent travaille encore dessus",
                "{title}: an agent is still working on it"
            );
        }
        let Some(head) = merge_request.head_sha.clone() else {
            refuse!("{title} : pas encore lue", "{title}: not read yet");
        };
        if delivery.head_sha.as_ref() != Some(&head) {
            refuse!(
                "{title} vient de changer : relisez-la d'abord",
                "{title} has just changed: read it again first"
            );
        }
        let is_draft = merge_request.state == Some(MergeRequestState::Draft);
        if let Err(error) = self.0.deps.forge.merge(reference.clone(), head, is_draft).await {
            refuse!("{title} : {error}", "{title}: {error}");
        }
        let mut content = self.store().delivery(&delivery.agent_id, &delivery.url)?;
        decide(&mut content, true);
        self.store()
            .save_delivery(&delivery.agent_id, &delivery.url, &content)?;
        self.read_merge_request(&agent, &merge_request).await?;
        self.emit(Event::Deliveries);
        Ok(())
    }

    pub fn approval_record(&self) -> Result<ApprovalRecord> {
        let mut record = ApprovalRecord::default();
        for content in self.store().list_deliveries()? {
            for is_agreed in content.agreements.into_values() {
                if is_agreed {
                    record.agreed += 1;
                } else {
                    record.disagreed += 1;
                }
            }
        }
        Ok(record)
    }
}

/// Notes whether the master decided as Atlas would have on what it would have approved.
fn decide(content: &mut DeliveryContent, is_accepted: bool) {
    if content.suggested_sha == content.assessed_sha
        && let Some(sha) = content.suggested_sha.clone()
    {
        content.agreements.insert(sha, is_accepted);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::contract::{SettingInput, SettingScope};
    use crate::forge::{Changes, ForgeReading};
    use crate::service::CompleteStepInput;
    use crate::testing::{Env, MR, reading, refusal};
    use atlas_link::settings::ON;

    pub(in crate::service) fn small() -> Changes {
        Changes::of(&[("src/export.rs", "@@ -1 +1 @@\n-a\n+b")])
    }

    /// An agent that delivered `MR`, which changes what `changes` says.
    pub(in crate::service) async fn delivered(env: &Env, changes: Changes) -> DeliveryRef {
        env.forge.set(MR, Ok(reading()));
        env.forge.set_changes(MR, changes);
        let agent = env.launch_with(&["review", "ship"]).await;
        env.walk_to(&agent.id, "ship").await;
        let input: CompleteStepInput = env.fields_for("ship", &[("mrUrl", MR), ("otherMrs", "none")]);
        env.service.complete_step(&agent.id, input).await.expect("ship");
        env.service.poll_merge_requests().await.expect("poll");
        // The reviewers get their say before the work is delivered.
        env.clock.advance_minutes(60);
        env.service.poll_merge_requests().await.expect("poll");
        DeliveryRef {
            agent_id: agent.id,
            url: MR.to_owned(),
            head_sha: Some("abc123".to_owned()),
        }
    }

    fn view(env: &Env) -> DeliveryView {
        let mut views = env.service.delivery_views().expect("views");
        assert_eq!(views.len(), 1);
        views.remove(0)
    }

    #[tokio::test]
    async fn shows_a_delivered_merge_request_with_its_risk_and_forgets_it_once_merged() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        let shown = view(&env);
        assert_eq!((shown.risk, shown.blocker), (Some(RiskLevel::VeryLow), None));
        assert_eq!((shown.added, shown.removed), (1, 1));
        env.service
            .merge_deliveries(std::slice::from_ref(&delivery))
            .await
            .expect("merge");
        assert_eq!(
            env.forge.merged(),
            [("gitlab.com/team/shop#7".to_owned(), "abc123".to_owned())]
        );
        assert!(env.service.delivery_views().expect("views").is_empty());
    }

    #[tokio::test]
    async fn only_notes_what_it_would_approve_until_the_master_turns_it_on() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        assert_eq!(view(&env).approval, Some(DeliveryApproval::Suggested));
        env.service.approve_delivery(&delivery, true).expect("approve");
        assert_eq!(view(&env).approval, Some(DeliveryApproval::Master));
        let agreed = ApprovalRecord {
            agreed: 1,
            disagreed: 0,
        };
        assert_eq!(env.service.approval_record().expect("record"), agreed);

        // Another commit: the approval no longer holds, and Atlas may now give its own.
        let input = SettingInput {
            key: APPROVE.to_owned(),
            value: Some(ON.to_owned()),
            scope: SettingScope::Everywhere,
        };
        env.service.set_setting(&input).expect("setting");
        let pushed = ForgeReading {
            head_sha: "def456".to_owned(),
            ..reading()
        };
        env.forge.set(MR, Ok(pushed));
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(view(&env).approval, Some(DeliveryApproval::Atlas));
        // The master still has the first commit in front of him.
        assert!(refusal(env.service.approve_delivery(&delivery, true)).contains("changer"));
        assert!(refusal(env.service.merge_deliveries(&[delivery]).await).contains("changer"));
        assert!(env.forge.merged().is_empty());
    }

    #[tokio::test]
    async fn never_suggests_what_is_risky_nor_what_still_waits_for_something() {
        let env = Env::new();
        delivered(&env, Changes::of(&[("src/payment.rs", "@@ -1 +1 @@\n+b")])).await;
        assert_eq!((view(&env).risk, view(&env).approval), (Some(RiskLevel::High), None));

        let env = Env::new();
        delivered(&env, small()).await;
        let broken = ForgeReading {
            pipeline: PipelineState::Failed,
            head_sha: "def456".to_owned(),
            ..reading()
        };
        env.forge.set(MR, Ok(broken));
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        let shown = view(&env);
        assert!(shown.blocker.is_some_and(|blocker| blocker.contains("échec")));
        assert_eq!(shown.approval, None);
    }

    #[tokio::test]
    async fn sends_the_agent_back_to_work_and_counts_the_disagreement() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        assert!(refusal(env.service.change_delivery(&delivery, "  ")).contains("changer"));
        env.service
            .change_delivery(&delivery, "Un accent manque")
            .expect("change");
        assert_eq!(env.agent(&delivery.agent_id).status, AgentStatus::Working);
        assert_eq!(env.service.approval_record().expect("record").disagreed, 1);
        let merged = env.service.merge_deliveries(&[delivery]).await;
        assert!(refusal(merged).contains("travaille encore"));
        assert!(env.forge.merged().is_empty());
    }
}
