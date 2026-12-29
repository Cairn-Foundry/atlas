// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What launches an agent: its planned steps and the checks of the request.

use serde::Deserialize;

use super::{Issue, is_brick_id};
use crate::brick::Effort;
use crate::language::tr;
use crate::text::to_camel_case;

/// Longest model name a planned step takes.
const MODEL_MAX_CHARS: usize = 100;

/// A step the orchestrator plans: a brick, and the model and effort that replace the brick's.
/// Written as the brick id alone, or as an object.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawPlannedStep")]
pub struct PlannedStep {
    pub brick: String,
    pub model: Option<String>,
    pub effort: Option<Effort>,
}

impl From<String> for PlannedStep {
    fn from(brick: String) -> Self {
        Self {
            brick,
            model: None,
            effort: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged, expecting = "a step is a brick id, or an object {brick, model?, effort?}")]
enum RawPlannedStep {
    Id(String),
    Object(RawStepObject),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStepObject {
    brick: String,
    model: Option<String>,
    effort: Option<String>,
}

impl TryFrom<RawPlannedStep> for PlannedStep {
    type Error = String;

    fn try_from(raw: RawPlannedStep) -> Result<Self, String> {
        let object = match raw {
            RawPlannedStep::Id(brick) => return Ok(brick.into()),
            RawPlannedStep::Object(object) => object,
        };
        let model = object.model.map(|model| parse_model(&model)).transpose()?;
        let effort = object.effort.map(|effort| parse_effort(&effort)).transpose()?;
        Ok(Self {
            brick: object.brick,
            model,
            effort,
        })
    }
}

/// The model goes to the command line, through `cmd.exe` on Windows: only the characters of a
/// model name pass.
fn parse_model(value: &str) -> Result<String, String> {
    let model = value.trim();
    let is_valid = !model.is_empty()
        && model.len() <= MODEL_MAX_CHARS
        && model
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '[' | ']'));
    if !is_valid {
        return Err(tr!("model invalide : « {value} »", "invalid model: \"{value}\""));
    }
    Ok(model.to_owned())
}

fn parse_effort(value: &str) -> Result<Effort, String> {
    Effort::parse(value.trim()).ok_or_else(|| {
        tr!(
            "effort inconnu : « {value} » (low, medium, high, xhigh ou max)",
            "unknown effort: \"{value}\" (low, medium, high, xhigh or max)"
        )
    })
}

/// What launches an agent. Its main project is found from `repo_path`, else from the first name of
/// `repos`, else from the prefix of `ticket_ref` (CAIRN-123 goes to the project declaring CAIRN).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateAgentInput {
    /// Without a ticket, `validated` draws a short name from the title.
    #[serde(default)]
    pub ticket_ref: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Names of the projects the agent works in, the main one first: one working folder each, on
    /// the same branch. `base_branch`, `worktree_path` and `in_place` only concern the main one.
    #[serde(default)]
    pub repos: Option<Vec<String>>,
    #[serde(default)]
    pub repo_path: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    /// The agent's workflow, in order; absent means the default workflow.
    #[serde(default)]
    pub steps: Option<Vec<PlannedStep>>,
    /// Brick the agent starts at; the ones before it are recorded as done outside Atlas.
    #[serde(default)]
    pub start_at: Option<String>,
    /// Why this workflow, shown in the chat.
    #[serde(default)]
    pub reason: Option<String>,
    /// Existing branch to work on, local or remote; absent means a new branch.
    #[serde(default)]
    pub branch: Option<String>,
    /// Branch the work starts from, instead of the project's. With `branch`, that branch is
    /// created from it when it exists nowhere.
    #[serde(default)]
    pub base_branch: Option<String>,
    /// Existing worktree to work in.
    #[serde(default)]
    pub worktree_path: Option<String>,
    /// Work in the main folder of the project, without a worktree.
    #[serde(default)]
    pub in_place: Option<bool>,
    /// New branch: its type (feat, fix...) and its short name.
    #[serde(default)]
    pub branch_type: Option<String>,
    #[serde(default)]
    pub branch_name: Option<String>,
    /// Merge request the work is about, for a review of an existing MR.
    #[serde(default)]
    pub mr_url: Option<String>,
    /// Channel the agent works for; absent opens one in its name.
    #[serde(default)]
    pub channel_id: Option<String>,
}

fn is_url(value: &str) -> bool {
    value.split_once("://").is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && !value.contains(char::is_whitespace)
            && scheme.chars().next().is_some_and(|first| first.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.'))
    })
}

impl CreateAgentInput {
    /// The input trimmed and checked, or what is wrong with it.
    pub fn validated(mut self) -> Result<Self, Vec<Issue>> {
        let mut issues = Vec::new();
        let mut non_empty = |path: &str, value: &Option<String>| {
            if value.as_deref() == Some("") {
                issues.push(Issue::new(path, &tr!("texte vide", "empty text")));
            }
        };
        let trimmed = |value: Option<String>| value.map(|text| text.trim().to_owned());
        self.reason = trimmed(self.reason);
        self.branch = trimmed(self.branch);
        self.base_branch = trimmed(self.base_branch);
        self.worktree_path = trimmed(self.worktree_path);
        self.branch_type = trimmed(self.branch_type);
        self.branch_name = trimmed(self.branch_name);
        self.channel_id = trimmed(self.channel_id);
        self.repos = self
            .repos
            .map(|names| names.iter().map(|name| name.trim().to_owned()).collect());
        self.ticket_ref = self.ticket_ref.trim().to_owned();
        if self.ticket_ref.is_empty()
            && let Some(title) = self.title.as_deref().filter(|title| !title.trim().is_empty())
        {
            self.ticket_ref = to_camel_case(title);
        }
        non_empty("ticketRef", &Some(self.ticket_ref.clone()));
        non_empty("title", &self.title);
        non_empty("repoPath", &self.repo_path);
        non_empty("reason", &self.reason);
        non_empty("branch", &self.branch);
        non_empty("baseBranch", &self.base_branch);
        non_empty("worktreePath", &self.worktree_path);
        non_empty("branchName", &self.branch_name);
        non_empty("channelId", &self.channel_id);
        if let Some(names) = &self.repos {
            if names.is_empty() || names.iter().any(String::is_empty) {
                issues.push(Issue::new(
                    "repos",
                    &tr!(
                        "au moins un projet, aucun nom vide",
                        "at least one project, no empty name"
                    ),
                ));
            }
            if names
                .iter()
                .enumerate()
                .any(|(index, name)| names[..index].contains(name))
            {
                issues.push(Issue::new(
                    "repos",
                    &tr!("un projet est nommé deux fois", "a project is named twice"),
                ));
            }
            if self.repo_path.is_some() {
                issues.push(Issue::new(
                    "repos",
                    &tr!("repos ou repoPath, pas les deux", "repos or repoPath, not both"),
                ));
            }
        }
        if let Some(steps) = &self.steps {
            if steps.is_empty() {
                issues.push(Issue::new("steps", &tr!("au moins une brique", "at least one brick")));
            }
            if !steps.iter().all(|step| is_brick_id(&step.brick)) {
                issues.push(Issue::new(
                    "steps",
                    &tr!("identifiant de brique invalide", "invalid brick id"),
                ));
            }
        }
        if self.start_at.as_deref().is_some_and(|start| !is_brick_id(start)) {
            issues.push(Issue::new(
                "startAt",
                &tr!("identifiant de brique invalide", "invalid brick id"),
            ));
        }
        if self
            .branch_type
            .as_deref()
            .is_some_and(|kind| kind.is_empty() || !kind.chars().all(|c| c.is_ascii_lowercase()))
        {
            issues.push(Issue::new(
                "branchType",
                &tr!("lettres minuscules seulement", "lowercase letters only"),
            ));
        }
        if self.mr_url.as_deref().is_some_and(|url| !is_url(url)) {
            issues.push(Issue::new("mrUrl", &tr!("lien invalide", "invalid link")));
        }
        if issues.is_empty() { Ok(self) } else { Err(issues) }
    }
}
