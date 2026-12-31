// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the deliveries: the open merge requests of the agents, how risky it is
//! to merge them, and what the user reads before he decides.

use serde::{Deserialize, Serialize};

use super::{MergeRequestState, PipelineState};

/// From the safest to the most dangerous.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RiskLevel {
    VeryLow,
    Low,
    Medium,
    High,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryKind {
    Feature,
    Fix,
    Docs,
    Tests,
    Config,
    /// A refactor, an optimisation, or anything else.
    Other,
}

/// An approval holds for the commit it was given on. The user's own is given on the forge too.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryApproval {
    User,
    /// Atlas approved it by itself.
    Atlas,
    /// Atlas would have, and does not as long as the user has not turned it on.
    Suggested,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryView {
    pub agent_id: String,
    pub url: String,
    pub head_sha: Option<String>,
    pub title: String,
    pub project: String,
    pub channel_id: Option<String>,
    pub state: MergeRequestState,
    pub pipeline: PipelineState,
    pub kind: DeliveryKind,
    /// None until its changes were read.
    pub risk: Option<RiskLevel>,
    /// Why it is not lower.
    pub reasons: Vec<String>,
    pub added: u32,
    pub removed: u32,
    /// What must end before it is merged without a look, none when nothing does.
    pub blocker: Option<String>,
    pub approval: Option<DeliveryApproval>,
    /// Whether the forge took the approval of the user for this commit.
    pub is_approved_on_forge: bool,
    /// Whether Atlas runs the application of the agent, for the user to try it.
    pub is_environment_open: bool,
    /// Set for a merge request of someone else, given to the user: Atlas only reviews it.
    pub assigned: Option<AssignedView>,
    /// None until its forge was read.
    pub target_branch: Option<String>,
    /// Its changes and those of its target branch no longer fit together.
    pub has_conflicts: bool,
    /// Its agent is done and can be sent back on a failed pipeline or on comments.
    pub has_feedback: bool,
    pub findings_state: FindingsState,
    pub merge_options: MergeOptions,
    /// Those whose approval holds on the forge, the user included.
    pub approvers: Vec<ApproverView>,
    /// Set once the user left it to a colleague.
    pub awaiting: Option<AwaitingState>,
    /// None until the user opened it.
    pub discussion: Option<DiscussionMark>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproverView {
    pub login: String,
    pub is_viewer: bool,
    /// False once something was pushed since.
    pub is_on_head: bool,
}

/// Where a merge request the user left to a colleague stands.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AwaitingState {
    /// Nobody did anything on it since: it asks nothing of the user.
    Waiting,
    /// Someone commented, approved or pushed: it is back to the user.
    Answered,
}

/// The discussion of a merge request, as told without opening it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscussionMark {
    pub channel_id: String,
    /// When Atlas last wrote in it.
    pub answered_at: Option<String>,
}

/// Body of `POST /api/deliveries/awaiting`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwaitingInput {
    #[serde(flatten)]
    pub delivery: DeliveryRef,
    pub is_awaiting: bool,
}

/// A thread still open on the forge. `GET /api/deliveries/threads` answers a list of them.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewThreadView {
    pub id: String,
    pub url: String,
    /// None for one about the whole merge request.
    pub path: Option<String>,
    /// In the file as the merge request leaves it, none when that line is gone.
    pub line: Option<u32>,
    pub comments: Vec<ReviewCommentView>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCommentView {
    pub author: String,
    pub is_viewer: bool,
    /// In Markdown.
    pub text: String,
    pub created_at: Option<String>,
}

/// Body of `POST /api/deliveries/threads`: what the user says in a thread, whether he closes it, or
/// both. Answers the threads still open.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadAnswerInput {
    #[serde(flatten)]
    pub delivery: DeliveryRef,
    pub thread_id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub is_resolved: bool,
}

/// What merging does besides: the choice of the user on this merge request, else his settings.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeOptions {
    pub deletes_branch: bool,
    pub squashes: bool,
}

/// Body of `POST /api/deliveries/options`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeOptionsInput {
    #[serde(flatten)]
    pub delivery: DeliveryRef,
    pub options: MergeOptions,
}

/// What the findings of a merge request are worth now.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindingsState {
    Current,
    /// Its agent is at rest and can be asked to fix them.
    Fixable,
    /// Something was pushed since: they are of another commit, and no longer shown.
    Outdated,
    /// The agent is about to review, for the first time or again, or is doing it.
    Renewing,
}

impl FindingsState {
    pub fn is_stale(self) -> bool {
        matches!(self, Self::Outdated | Self::Renewing)
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssignedView {
    pub author: String,
    pub review: ReviewProgress,
    /// What the user said on the forge of the last commit: it is for the author to go on.
    pub verdict: Option<Verdict>,
    /// Whether the findings of the report were posted on the forge for the last commit.
    pub is_published: bool,
}

/// What a reviewer says of a merge request on its forge, apart from approving it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Comment,
    RequestChanges,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewProgress {
    UnderWay,
    /// The report is about the last commit.
    UpToDate,
    /// Something was pushed since the report.
    Outdated,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileStatus {
    /// The file did not exist before.
    Added,
    Removed,
    /// Edited, moved, or both.
    #[default]
    Changed,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    /// Where it was, for a file that moved.
    pub previous_path: Option<String>,
    pub status: FileStatus,
    pub added: u32,
    pub removed: u32,
    /// Its hunks in unified format, none for a file that is binary or too large to show.
    pub patch: Option<String>,
    pub is_test: bool,
}

/// What the agent said of its work, under a title for the user.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliverySection {
    pub title: String,
    pub text: String,
    /// To read first; the others are details the user opens when he wants them.
    pub is_main: bool,
}

/// From the most serious to the least.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindingSeverity {
    Critical,
    High,
    Medium,
    Low,
    Nitpick,
}

/// One thing a review found.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FindingView {
    pub severity: Option<FindingSeverity>,
    /// Such as `Data Integrity`.
    pub category: Option<String>,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub title: String,
    /// In Markdown, empty when the title says it all.
    pub text: String,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobState {
    Pending,
    Running,
    Success,
    Failed,
    Canceled,
    /// Not run, or waiting for someone to start it.
    Skipped,
}

/// A job of the pipeline of a delivery. `GET /api/deliveries/pipeline` answers a list of them.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub name: String,
    /// The stage or the workflow it belongs to.
    pub stage: Option<String>,
    pub state: JobState,
    /// Its failure does not fail the pipeline.
    pub is_optional: bool,
    pub url: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
}

/// Query of `GET /api/deliveries/file`: a file as the merge request leaves it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryFileQuery {
    pub agent_id: String,
    pub url: String,
    pub path: String,
}

/// Answer of `GET /api/deliveries/file`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileText {
    pub text: String,
}

/// Query of `GET /api/deliveries/pictures`: a picture a merge request changes.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryPicturesQuery {
    pub agent_id: String,
    pub url: String,
    pub path: String,
    pub previous_path: Option<String>,
}

/// Answer of `GET /api/deliveries/pictures`: the bytes of both sides in base 64, none on the side
/// the file is not on.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilePictures {
    pub before: Option<String>,
    pub after: Option<String>,
}

/// Answer of `GET /api/deliveries`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryDetail {
    pub sections: Vec<DeliverySection>,
    /// None without a review of the last commit, or when its report could not be told apart: it is
    /// then a section.
    pub findings: Option<Vec<FindingView>>,
    /// Why the review gave its level of risk.
    pub risk_note: Option<String>,
    pub captures: Vec<CaptureView>,
    /// None when nothing says where to try it.
    pub environment: Option<EnvironmentView>,
    pub files: Vec<FileChange>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaptureMoment {
    Before,
    After,
}

impl CaptureMoment {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Before, Self::After]
            .into_iter()
            .find(|moment| moment.as_str() == value)
    }
}

/// A screen the work changes, as the agent saw it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CaptureView {
    pub screen: String,
    pub before: Option<PictureView>,
    pub after: Option<PictureView>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PictureView {
    pub caption: String,
    /// Its file on this machine, which the client reads itself.
    pub path: String,
}

/// Where a delivery can be tried.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum EnvironmentView {
    /// The forge deployed it.
    Online { url: String },
    /// Atlas starts it from the folder of the agent when asked to.
    Local,
}

/// Answer of `POST /api/deliveries/environment`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EnvironmentAddress {
    pub url: String,
}

/// How often the user decided as Atlas would have.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ApprovalRecord {
    pub agreed: u32,
    pub disagreed: u32,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryRef {
    pub agent_id: String,
    pub url: String,
    /// The commit the user has in front of him: what he decides holds for that one only.
    pub head_sha: Option<String>,
}

/// Body of `POST /api/deliveries/approve`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproveDeliveryInput {
    #[serde(flatten)]
    pub delivery: DeliveryRef,
    pub is_approved: bool,
}

/// Body of `POST /api/deliveries/verdict`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerdictInput {
    #[serde(flatten)]
    pub delivery: DeliveryRef,
    pub verdict: Verdict,
    #[serde(default)]
    pub text: String,
    /// Whether the findings of the report go with it, each on its line.
    #[serde(default)]
    pub has_findings: bool,
}

/// Answer of `POST /api/deliveries/discussion`: the thread that holds the questions of the user
/// about a merge request.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscussionView {
    pub channel_id: String,
}

/// Someone a merge request can be given to.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonView {
    /// What the forge knows the account by.
    pub login: String,
    /// None on a forge that does not say it.
    pub name: Option<String>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LabelView {
    pub name: String,
    /// Six hexadecimal digits.
    pub color: String,
}

/// Answer of `GET` and `POST /api/deliveries/triage`: who the merge request is given to, its labels
/// and its target branch, as its forge has them now, with those it could get.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageView {
    pub author: String,
    pub people: Vec<PersonView>,
    pub labels: Vec<LabelView>,
    pub assignees: Vec<String>,
    pub reviewers: Vec<String>,
    pub chosen_labels: Vec<String>,
    pub branches: Vec<String>,
    pub target: String,
    /// The account of the user on the forge, none when it does not say it.
    pub viewer: Option<String>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TriageField {
    Assignees,
    Reviewers,
    Labels,
    /// The branch it merges into: exactly one name.
    Target,
}

/// Body of `POST /api/deliveries/triage`: the field then holds these names, and only them.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageInput {
    #[serde(flatten)]
    pub delivery: DeliveryRef,
    pub field: TriageField,
    pub names: Vec<String>,
}

/// Body of `POST /api/deliveries/merge`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MergeDeliveriesInput {
    pub deliveries: Vec<DeliveryRef>,
}
