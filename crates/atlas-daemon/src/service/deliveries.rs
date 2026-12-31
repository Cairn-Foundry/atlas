// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The deliveries: the open merge requests of the agents, read and decided on in Atlas.

use atlas_link::settings::{APPROVE, DELETE_BRANCH, SQUASH};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::Duration;

use crate::clock::parse_iso;
use crate::contract::{
    AgentStatus, ApprovalRecord, AwaitingState, CreateAgentInput, DeliveryApproval, DeliveryDetail, DeliveryFileQuery,
    DeliveryKind, DeliveryPicturesQuery, DeliveryRef, DeliverySection, DeliveryView, FilePictures, FileText,
    FindingsState, JobView, MergeOptions, MergeRequestState, PipelineState, PlannedStep, ReviewProgress, RiskLevel,
    StepState, TriageField, TriageInput, TriageView,
};
use crate::error::{Result, refuse};
use crate::forge::{ChangedFile, MergeRequestRef, parse_merge_request_url};
use crate::language::tr;
use crate::report::{read_findings, risk_note, says_nothing};
use crate::risk::{assess, kind_of, read_level};
use crate::store::{AgentRecord, DeliveryContent, MergeRequestRecord, StepRecord};

use super::review_threads::awaiting_of;
use super::reviews::assigned_view;
use super::{AgentService, Event};

/// Merge requests read at the same time when the user asks for all of them.
const READ_TOGETHER: usize = 6;
/// The step of an agent launched to resolve conflicts.
const RESOLVING_BRICK: &str = "implementation";
/// How long Atlas leaves the reviewers, bots included, before it approves by itself.
const SETTLED_MINUTES: i64 = 5;
/// The field a review writes to raise the risk of what it read.
const RISK_FIELD: &str = "risk";

/// What a step writes of a merge request: of the work it made, or of what it read.
const WORD_FIELDS: [&str; 2] = ["done", "findings"];

/// A merge request and, among the agents that follow it, the one shown with it.
struct Followed<'a> {
    reference: MergeRequestRef,
    agent: &'a AgentRecord,
    merge_request: &'a MergeRequestRecord,
    state: MergeRequestState,
    /// Whether any of the agents that follow it may still push on it.
    is_changing: bool,
}

/// When the agent last said something of its merge requests.
fn spoke_at(agent: &AgentRecord) -> Option<&str> {
    let has_word = |step: &&StepRecord| {
        let output = step.output.as_ref().filter(|_| step.is_finished());
        output.is_some_and(|output| WORD_FIELDS.iter().any(|field| output.contains_key(*field)))
    };
    agent
        .steps
        .iter()
        .rev()
        .find(has_word)
        .and_then(|step| step.ended_at.as_deref())
}

/// What the last finished step that has `field` wrote in it, word for word.
pub(super) fn last_written<'a>(agent: &'a AgentRecord, field: &str) -> Option<&'a str> {
    let mut finished = agent.steps.iter().rev().filter(|step| step.is_finished());
    finished
        .find_map(|step| step.output.as_ref()?.get(field))
        .map(String::as_str)
}

/// What the last finished step that wrote `field` said in it.
fn last_output<'a>(agent: &'a AgentRecord, field: &str) -> Option<&'a str> {
    last_written(agent, field).filter(|text| !says_nothing(text))
}

fn last_review(agent: &AgentRecord) -> Option<&StepRecord> {
    agent
        .steps
        .iter()
        .rev()
        .find(|step| step.state == StepState::Done && step.findings.is_some() && step.brick_id == "review")
}

/// What must end before a merge request, whose agent is done with it, is merged without a look.
pub(super) fn blocker(merge_request: &MergeRequestRecord, risk: Option<RiskLevel>) -> Option<String> {
    if risk.is_none() {
        return Some(tr!("pas encore lue", "not read yet"));
    }
    if merge_request.has_conflicts {
        let target = merge_request.target_branch.as_deref().unwrap_or_default();
        return Some(tr!("en conflit avec {target}", "in conflict with {target}"));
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
pub(super) fn risk_of(
    agent: &AgentRecord,
    merge_request: &MergeRequestRecord,
    content: &DeliveryContent,
) -> Option<RiskLevel> {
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
            DeliveryApproval::User
        })
    } else {
        (content.suggested_sha.as_ref() == Some(head)).then_some(DeliveryApproval::Suggested)
    }
}

impl AgentService {
    pub fn delivery_views(&self) -> Result<Vec<DeliveryView>> {
        let agents = self.store().list_agents(false)?;
        // Several agents may follow one merge request, such as its author and a reviewer: it is
        // shown once, as the last of them left it.
        let mut followed: Vec<Followed> = Vec::new();
        for agent in &agents {
            for merge_request in &agent.merge_requests {
                let state = merge_request.state.filter(|state| !state.is_final());
                let (Some(state), Some(reference)) = (state, parse_merge_request_url(&merge_request.url)) else {
                    continue;
                };
                let is_changing = agent.status == AgentStatus::Working;
                match followed.iter_mut().find(|known| known.reference == reference) {
                    Some(known) => {
                        known.is_changing |= is_changing;
                        if spoke_at(agent) >= spoke_at(known.agent) {
                            (known.agent, known.merge_request, known.state) = (agent, merge_request, state);
                        }
                    }
                    None => followed.push(Followed {
                        reference,
                        agent,
                        merge_request,
                        state,
                        is_changing,
                    }),
                }
            }
        }
        let discussions = self.store().discussion_marks()?;
        let mut views = Vec::with_capacity(followed.len());
        for followed in followed {
            let discussed = discussions
                .iter()
                .find(|(url, _)| parse_merge_request_url(url).as_ref() == Some(&followed.reference));
            let discussion = discussed.map(|(_, mark)| mark.clone());
            views.push(DeliveryView {
                discussion,
                ..self.delivery_view(followed)?
            });
        }
        // The safest first, and what is not read yet at the end.
        views.sort_by_key(|view| view.risk.map_or((1, RiskLevel::High), |risk| (0, risk)));
        Ok(views)
    }

    fn delivery_view(&self, followed: Followed) -> Result<DeliveryView> {
        let Followed {
            reference,
            agent,
            merge_request,
            state,
            is_changing,
        } = followed;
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
        let findings_state = self.findings_state(agent, merge_request)?;
        let approval = approval_of(merge_request, &content);
        let is_answered = approval == Some(DeliveryApproval::User)
            || assigned.as_ref().is_some_and(|assigned| assigned.verdict.is_some());
        let changed = || tr!("modifiée depuis la dernière review", "changed since the last review");
        let awaiting = awaiting_of(merge_request, &content);
        let waits = || tr!("attend un retour", "waits for a colleague");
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
                Some(ReviewProgress::Outdated) => Some(changed()),
                // It counts again once its author pushes something.
                Some(ReviewProgress::UpToDate) if is_answered => Some(tr!("attend son auteur", "waits for its author")),
                None if is_changing => Some(tr!(
                    "un agent travaille encore dessus",
                    "an agent is still working on it"
                )),
                Some(ReviewProgress::UpToDate) | None => blocker(merge_request, risk)
                    .or_else(|| (findings_state == FindingsState::Outdated).then(changed))
                    .or_else(|| (awaiting == Some(AwaitingState::Waiting)).then(waits)),
            },
            approvers: merge_request.reviews.approvers.clone(),
            awaiting,
            discussion: None,
            findings_state,
            merge_options: self.merge_options(agent, &content)?,
            approval,
            is_approved_on_forge: content.approved_sha.is_some()
                && content.approved_sha == content.forge_approved_sha
                && content.approved_sha == merge_request.head_sha,
            is_environment_open: self.is_environment_open(&agent.id),
            assigned,
            target_branch: merge_request.target_branch.clone(),
            has_conflicts: merge_request.has_conflicts,
            has_feedback: !is_changing && self.has_feedback(agent, merge_request)?,
        })
    }

    /// The agents on the board that follow a merge request, whichever way its link is written.
    pub(super) fn followers(&self, reference: &MergeRequestRef) -> Result<Vec<AgentRecord>> {
        let mut agents = self.store().list_agents(false)?;
        agents.retain(|agent| {
            let mut links = agent.merge_requests.iter();
            links.any(|followed| parse_merge_request_url(&followed.url).as_ref() == Some(reference))
        });
        Ok(agents)
    }

    /// The changes are no longer those that were read: they, and what was decided on them, are read
    /// again.
    pub(super) fn forget_assessment(&self, agent_id: &str, url: &str) -> Result<()> {
        let content = DeliveryContent {
            assessed_sha: None,
            approved_sha: None,
            suggested_sha: None,
            is_approved_by_atlas: false,
            ..self.store().delivery(agent_id, url)?
        };
        self.store().save_delivery(agent_id, url, &content)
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
                    // Read again: the user may have decided meanwhile.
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

    /// Approves what Atlas may approve by itself, or notes that it would have while the user has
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
            let ended = agent
                .steps
                .iter()
                .filter_map(|step| parse_iso(step.ended_at.as_deref()?));
            let is_settled = ended
                .max()
                .is_none_or(|ended| self.now() - ended >= Duration::minutes(SETTLED_MINUTES));
            if !is_reviewed || !is_settled || self.is_agent_from_outside(&agent)? {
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

    /// What the user reads before he decides: what the agent said of its work, and the changes.
    pub async fn delivery_detail(&self, delivery: &DeliveryRef) -> Result<DeliveryDetail> {
        let (agent, merge_request, reference) = self.require_delivery(delivery)?;
        let is_stale = self.findings_state(&agent, &merge_request)?.is_stale();
        let findings = last_written(&agent, "findings").and_then(read_findings);
        let findings = findings.filter(|_| !is_stale);
        let report = tr!("Rapport de la review", "Report of the review");
        let sections = [
            ("done", tr!("Ce qui change", "What changes"), true),
            ("summary", tr!("Ce qui change", "What changes"), true),
            // Whole among the details as well: nothing of it is lost by telling the findings apart.
            ("findings", report, findings.is_none() && !is_stale),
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

    /// A picture of a delivery, before and after it.
    pub async fn delivery_pictures(&self, query: DeliveryPicturesQuery) -> Result<FilePictures> {
        let delivery = DeliveryRef {
            agent_id: query.agent_id,
            url: query.url,
            head_sha: None,
        };
        let (_, merge_request, reference) = self.require_delivery(&delivery)?;
        let Some(head) = merge_request.head_sha else {
            refuse!("cette MR n'a pas encore été lue", "this MR was not read yet");
        };
        let file = ChangedFile {
            path: query.path,
            previous_path: query.previous_path,
        };
        match self.0.deps.forge.sides(reference, head, file).await {
            Ok(sides) => Ok(FilePictures {
                before: sides.before.map(|bytes| STANDARD.encode(bytes)),
                after: sides.after.map(|bytes| STANDARD.encode(bytes)),
            }),
            Err(error) => refuse!("image illisible : {error}", "unreadable picture: {error}"),
        }
    }

    /// Has the conflicts of a delivery with its target branch resolved: by the agent that wrote it,
    /// else by a new one in its channel.
    pub async fn resolve_conflicts(&self, delivery: &DeliveryRef) -> Result<()> {
        let (agent, merge_request, reference) = self.require_delivery(delivery)?;
        if !merge_request.has_conflicts {
            refuse!("cette MR n'a pas de conflit", "this MR has no conflict");
        }
        let mut author = None;
        for follower in self.followers(&reference)? {
            if self.is_reviewing_assigned(&follower)? {
                refuse!(
                    "cette MR vous est attribuée : c'est à son auteur de résoudre ses conflits",
                    "this MR is assigned to you: it is for its author to resolve its conflicts"
                );
            }
            if follower.status == AgentStatus::Working {
                refuse!("un agent travaille encore dessus", "an agent is still working on it");
            }
            if !self.is_reviewing(&follower)? {
                author = Some(follower);
            }
        }
        let target = merge_request.target_branch.unwrap_or_default();
        let words = format!(
            "The merge request {} conflicts with its target branch `{target}`, and the user asks for the conflicts to \
             be resolved.\nOn the branch of the merge request, up to date with its remote: fetch, merge \
             `origin/{target}` into it, and resolve each conflict so that what both sides meant still holds: read the \
             commits behind each side before you choose. Never drop a change to make a conflict go away. A conflict \
             only the user can settle: ask him, with the two readings and the one you recommend.\nThen build, run \
             the tests of what the conflicts touched, commit and push on the same branch, without forcing. Change \
             nothing else, and do not merge the merge request.",
            merge_request.url
        );
        match author {
            Some(author) => drop(self.send_to_agent(&author.id, &words)?),
            None => {
                let input = CreateAgentInput {
                    ticket_ref: agent.ticket().unwrap_or_default().to_owned(),
                    title: Some(tr!("Conflits de {}", "Conflicts of {}", agent.ticket_ref)),
                    repo_path: Some(agent.repo_path.clone()),
                    mr_url: Some(merge_request.url.clone()),
                    channel_id: agent.channel.as_ref().map(|channel| channel.id.clone()),
                    steps: Some(vec![PlannedStep::from(RESOLVING_BRICK.to_owned())]),
                    note: Some(words),
                    reason: Some(tr!(
                        "Cette MR est en conflit avec {target} : je m'en occupe.",
                        "This MR conflicts with {target}: I am on it."
                    )),
                    ..CreateAgentInput::default()
                };
                self.launch(input).await?;
            }
        }
        self.emit(Event::Deliveries);
        Ok(())
    }

    /// Who a delivery is given to on its forge, its labels and its target branch.
    pub async fn triage(&self, delivery: &DeliveryRef) -> Result<TriageView> {
        let (_, _, reference) = self.require_delivery(delivery)?;
        match self.0.deps.forge.triage(reference).await {
            Ok(triage) => Ok(triage),
            Err(error) => refuse!("MR illisible : {error}", "unreadable MR: {error}"),
        }
    }

    /// The user sets who a delivery is given to, its labels or its target branch, on its forge.
    /// Answers what the forge then has: it may keep one assignee out of several.
    pub async fn set_triage(&self, input: TriageInput) -> Result<TriageView> {
        let (agent, merge_request, reference) = self.require_delivery(&input.delivery)?;
        if let Err(error) = self.0.deps.forge.set_triage(reference, input.field, input.names).await {
            refuse!("la forge a refusé : {error}", "the forge refused: {error}");
        }
        if input.field == TriageField::Target {
            // Neither the changes nor the conflicts are the same against another branch.
            self.read_merge_request(&agent, &merge_request).await?;
        }
        self.triage(&input.delivery).await
    }

    /// Reads every open merge request again, then looks for those given to the user meanwhile.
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
        self.poll_project_merge_requests().await
    }

    /// The user approves, or takes his approval back, in Atlas and on the forge. A forge that
    /// refuses the approval, as GitHub does on one's own work, leaves it in Atlas.
    pub async fn approve_delivery(&self, delivery: &DeliveryRef, is_approved: bool) -> Result<()> {
        if !is_approved {
            self.take_forge_approval_back(delivery).await?;
        }
        let (agent, merge_request, reference) = self.require_delivery(delivery)?;
        let mut content = self.store().delivery(&delivery.agent_id, &delivery.url)?;
        let head = &merge_request.head_sha;
        if is_approved && (head.is_none() || *head != content.assessed_sha || *head != delivery.head_sha) {
            refuse!(
                "cette MR vient de changer : relisez-la d'abord",
                "this MR has just changed: read it again first"
            );
        }
        let approved_sha = merge_request.head_sha.clone().filter(|_| is_approved);
        content.approved_sha.clone_from(&approved_sha);
        content.is_approved_by_atlas = false;
        decide(&mut content, is_approved);
        self.store()
            .save_delivery(&delivery.agent_id, &delivery.url, &content)?;
        self.emit(Event::Deliveries);
        self.emit_channel(agent.channel.as_ref().map(|channel| channel.id.as_str()))?;
        let Some(head) = approved_sha else {
            return Ok(());
        };
        if let Err(error) = self.0.deps.forge.approve(reference, head.clone(), true).await {
            refuse!(
                "approuvée dans Atlas, mais pas sur la forge : {error}",
                "approved in Atlas, but not on the forge: {error}"
            );
        }
        self.note_forge_approval(delivery, Some(head))?;
        // Those who approve are shown as the forge has them.
        self.read_merge_request(&agent, &merge_request).await
    }

    fn note_forge_approval(&self, delivery: &DeliveryRef, sha: Option<String>) -> Result<()> {
        let content = DeliveryContent {
            forge_approved_sha: sha,
            ..self.store().delivery(&delivery.agent_id, &delivery.url)?
        };
        self.store()
            .save_delivery(&delivery.agent_id, &delivery.url, &content)?;
        self.emit(Event::Deliveries);
        Ok(())
    }

    /// Nothing to ask the forge when the approval never went further than Atlas.
    async fn take_forge_approval_back(&self, delivery: &DeliveryRef) -> Result<()> {
        let (agent, merge_request, reference) = self.require_delivery(delivery)?;
        let content = self.store().delivery(&delivery.agent_id, &delivery.url)?;
        let Some(sha) = content.forge_approved_sha else {
            return Ok(());
        };
        if let Err(error) = self.0.deps.forge.approve(reference, sha, false).await {
            refuse!(
                "l'approbation n'a pas pu être retirée de la forge : {error}",
                "the approval could not be taken back from the forge: {error}"
            );
        }
        self.note_forge_approval(delivery, None)?;
        self.read_merge_request(&agent, &merge_request).await
    }

    /// What merging does to the branch and to its commits: what the user chose for this merge
    /// request, else what his settings say for its project.
    fn merge_options(&self, agent: &AgentRecord, content: &DeliveryContent) -> Result<MergeOptions> {
        let chosen = |choice: Option<bool>, key| match choice {
            Some(choice) => Ok(choice),
            None => self.is_on_in(key, Some(&agent.repo_path)),
        };
        Ok(MergeOptions {
            deletes_branch: chosen(content.deletes_branch, DELETE_BRANCH)?,
            squashes: chosen(content.squashes, SQUASH)?,
        })
    }

    pub fn set_merge_options(&self, delivery: &DeliveryRef, options: MergeOptions) -> Result<()> {
        self.require_delivery(delivery)?;
        let content = DeliveryContent {
            deletes_branch: Some(options.deletes_branch),
            squashes: Some(options.squashes),
            ..self.store().delivery(&delivery.agent_id, &delivery.url)?
        };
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
        if self
            .followers(&reference)?
            .iter()
            .any(|follower| follower.status == AgentStatus::Working)
        {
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
        let content = self.store().delivery(&delivery.agent_id, &delivery.url)?;
        let options = self.merge_options(&agent, &content)?;
        let merged = self
            .0
            .deps
            .forge
            .merge(reference.clone(), head, is_draft, options)
            .await;
        if let Err(error) = merged {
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

/// Notes whether the user decided as Atlas would have on what it would have approved.
pub(super) fn decide(content: &mut DeliveryContent, is_accepted: bool) {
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
            [(
                "gitlab.com/team/shop#7".to_owned(),
                "abc123".to_owned(),
                MergeOptions::default()
            )]
        );
        assert!(env.service.delivery_views().expect("views").is_empty());
        // He merged it: the main thread does not tell him.
        crate::testing::settle().await;
        let told = env.messages().into_iter().filter(|message| message.agent_id.is_none());
        let told: Vec<String> = told.map(|message| message.text).collect();
        assert!(!told.iter().any(|text| text.contains("mergé")), "{told:?}");
    }

    #[tokio::test]
    async fn only_notes_what_it_would_approve_until_the_user_turns_it_on() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        assert_eq!(view(&env).approval, Some(DeliveryApproval::Suggested));
        env.service.approve_delivery(&delivery, true).await.expect("approve");
        assert_eq!(view(&env).approval, Some(DeliveryApproval::User));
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
        assert_eq!(view(&env).approval, None, "nobody reviewed that commit yet");
        env.walk_to(&delivery.agent_id, "ship").await;
        let input = env.fields_for("ship", &[("mrUrl", MR), ("otherMrs", "none")]);
        env.service
            .complete_step(&delivery.agent_id, input)
            .await
            .expect("ship");
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(view(&env).approval, Some(DeliveryApproval::Atlas));
        assert!(!view(&env).is_approved_on_forge);
        assert_eq!(env.forge.approvals().len(), 1, "only the user approves in his name");
        // The user still has the first commit in front of him.
        assert!(refusal(env.service.approve_delivery(&delivery, true).await).contains("changer"));
        assert!(refusal(env.service.merge_deliveries(&[delivery]).await).contains("changer"));
        assert!(env.forge.merged().is_empty());
    }

    #[tokio::test]
    async fn approves_on_the_forge_too_and_keeps_in_atlas_what_the_forge_refuses() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        env.forge.fail_with(Some("sa propre PR".to_owned()));
        assert!(refusal(env.service.approve_delivery(&delivery, true).await).contains("sa propre PR"));
        let shown = view(&env);
        assert_eq!(
            (shown.approval, shown.is_approved_on_forge),
            (Some(DeliveryApproval::User), false)
        );
        // Nothing was given there: nothing is taken back.
        env.service.approve_delivery(&delivery, false).await.expect("back");

        env.forge.fail_with(None);
        env.service.approve_delivery(&delivery, true).await.expect("approve");
        assert!(view(&env).is_approved_on_forge);
        env.forge.fail_with(Some("indisponible".to_owned()));
        assert!(refusal(env.service.approve_delivery(&delivery, false).await).contains("indisponible"));
        assert!(view(&env).is_approved_on_forge, "still given there");
        env.forge.fail_with(None);
        env.service.approve_delivery(&delivery, false).await.expect("back");
        let shown = view(&env);
        assert!(shown.approval != Some(DeliveryApproval::User) && !shown.is_approved_on_forge);
        let asked = |is_approved| ("gitlab.com/team/shop#7".to_owned(), "abc123".to_owned(), is_approved);
        assert_eq!(env.forge.approvals(), [asked(true), asked(false)]);
    }

    #[tokio::test]
    async fn never_suggests_what_is_risky_nor_what_still_waits_for_something() {
        let env = Env::new();
        delivered(&env, Changes::of(&[("src/payment.rs", "@@ -1 +1 @@\n+b")])).await;
        assert_eq!((view(&env).risk, view(&env).approval), (Some(RiskLevel::High), None));

        let env = Env::new();
        delivered(&env, small()).await;
        // Otherwise its agent goes back to it at once.
        let input = SettingInput {
            key: atlas_link::settings::FEEDBACK.to_owned(),
            value: Some(atlas_link::settings::OFF.to_owned()),
            scope: SettingScope::Everywhere,
        };
        env.service.set_setting(&input).expect("setting");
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

    /// Another agent, given the merge request of `delivery` to review it.
    async fn reviewer_of(env: &Env, delivery: &DeliveryRef) -> String {
        let input = CreateAgentInput {
            ticket_ref: "SHOP-2".to_owned(),
            steps: Some(vec![PlannedStep::from("review-mr".to_owned())]),
            mr_url: Some(format!("{}#note_1", delivery.url)),
            ..env.launch_input()
        };
        let reviewer = env.launch(input).await;
        env.service.poll_merge_requests().await.expect("poll");
        reviewer.id
    }

    #[tokio::test]
    async fn shows_once_a_merge_request_two_agents_follow_as_the_last_of_them_left_it() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        assert_eq!(view(&env).agent_id, delivery.agent_id);
        let reviewer = reviewer_of(&env, &delivery).await;
        // Until its report, what the first one said still holds, but nothing is merged meanwhile.
        let shown = view(&env);
        assert_eq!(shown.agent_id, delivery.agent_id);
        assert!(
            shown
                .blocker
                .is_some_and(|blocker| blocker.contains("travaille encore"))
        );
        assert!(refusal(env.service.merge_deliveries(&[delivery]).await).contains("travaille encore"));
        env.clock.advance_minutes(1);
        env.close_step(&reviewer).await;
        assert_eq!(view(&env).agent_id, reviewer);
    }

    async fn in_conflict(env: &Env) {
        let conflicting = ForgeReading {
            has_conflicts: Some(true),
            ..reading()
        };
        env.forge.set(MR, Ok(conflicting));
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
    }

    #[tokio::test]
    async fn has_the_author_of_a_merge_request_in_conflict_resolve_it() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        assert!(refusal(env.service.resolve_conflicts(&delivery).await).contains("pas de conflit"));
        in_conflict(&env).await;
        assert_eq!(view(&env).blocker.as_deref(), Some("en conflit avec main"));
        // A forge that is still checking says nothing new.
        let checking = ForgeReading {
            has_conflicts: None,
            ..reading()
        };
        env.forge.set(MR, Ok(checking));
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        assert!(view(&env).has_conflicts);

        env.service.resolve_conflicts(&delivery).await.expect("resolve");
        assert_eq!(env.agent(&delivery.agent_id).status, AgentStatus::Working);
        assert_eq!(env.store.list_agents(false).expect("agents").len(), 1);
        assert!(refusal(env.service.resolve_conflicts(&delivery).await).contains("travaille encore"));
    }

    #[tokio::test]
    async fn launches_an_agent_on_the_conflicts_of_a_merge_request_atlas_only_reviewed() {
        let env = Env::new();
        env.forge.set_changes(MR, small());
        env.forge.set(MR, Ok(reading()));
        let asked = DeliveryRef {
            agent_id: String::new(),
            url: MR.to_owned(),
            head_sha: None,
        };
        let reviewer = reviewer_of(&env, &asked).await;
        env.close_step(&reviewer).await;
        in_conflict(&env).await;
        let shown = view(&env);
        let delivery = DeliveryRef {
            agent_id: shown.agent_id,
            url: shown.url,
            head_sha: None,
        };
        env.service.resolve_conflicts(&delivery).await.expect("resolve");
        let agents = env.store.list_agents(false).expect("agents");
        assert_eq!(agents.len(), 2);
        let resolver = &agents[1];
        assert_eq!(resolver.channel, agents[0].channel);
        assert_eq!(resolver.step_id, RESOLVING_BRICK);
        assert!(
            resolver
                .note
                .as_deref()
                .is_some_and(|note| note.contains("`origin/main`"))
        );
    }

    #[tokio::test]
    async fn reads_the_changes_again_once_the_target_branch_is_another_one() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        env.service.approve_delivery(&delivery, true).await.expect("approve");
        env.forge
            .set_changes(MR, Changes::of(&[("src/payment.rs", "@@ -1 +1 @@\n+b")]));
        let input = TriageInput {
            delivery,
            field: TriageField::Target,
            names: vec!["release".to_owned()],
        };
        env.service.set_triage(input).await.expect("target");
        let shown = view(&env);
        assert_eq!(shown.target_branch.as_deref(), Some("release"));
        assert_eq!((shown.risk, shown.approval), (Some(RiskLevel::High), None));
    }

    #[tokio::test]
    async fn merges_with_the_settings_until_the_user_chooses_on_the_merge_request() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        assert_eq!(view(&env).merge_options, MergeOptions::default());
        let input = SettingInput {
            key: SQUASH.to_owned(),
            value: Some(ON.to_owned()),
            scope: SettingScope::Everywhere,
        };
        env.service.set_setting(&input).expect("setting");
        let squashed = MergeOptions {
            squashes: true,
            deletes_branch: false,
        };
        assert_eq!(view(&env).merge_options, squashed);
        let chosen = MergeOptions {
            squashes: false,
            deletes_branch: true,
        };
        env.service.set_merge_options(&delivery, chosen).expect("options");
        assert_eq!(view(&env).merge_options, chosen);
        env.service.merge_deliveries(&[delivery]).await.expect("merge");
        assert_eq!(env.forge.merged()[0].2, chosen);
    }

    #[tokio::test]
    async fn never_merges_what_an_agent_still_changes() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        env.service
            .send_to_agent(&delivery.agent_id, "Un accent manque")
            .expect("message");
        let merged = env.service.merge_deliveries(&[delivery]).await;
        assert!(refusal(merged).contains("travaille encore"));
        assert!(env.forge.merged().is_empty());
    }
}
