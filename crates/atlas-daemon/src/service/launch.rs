// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Launching an agent: its workflow, its folder and its first session.

use crate::language::tr;
use foundry_git::{Workspace, WorkspaceRequest};

use crate::contract::{CreateAgentInput, MessageKind, PlannedStep, RepoView, StepState};
use crate::error::{Result, refuse};
use crate::projects::{LaunchRepo, ticket_prefix};
use crate::store::{AgentRecord, NewAgent};
use crate::text::to_camel_case;
use crate::workflow::{command_placeholders, default_workflow, workflow_issues};

use super::AgentService;
use super::steps::brick_ids;
use super::workspaces::discard_new_folders;

const DEFAULT_BRANCH_TYPE: &str = "feat";

/// `value` as one part of a branch name.
fn branch_part(value: &str) -> String {
    let mut part = String::new();
    let mut is_in_invalid_run = false;
    for character in value.trim().chars() {
        let is_valid = character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-');
        if is_valid {
            part.push(character);
        } else if !is_in_invalid_run {
            part.push('-');
        }
        is_in_invalid_run = !is_valid;
    }
    part
}

impl AgentService {
    fn new_branch_name(&self, input: &CreateAgentInput, repo_path: &str) -> Result<String> {
        let title = input.title.as_deref();
        // Without a ticket, the reference is only the title again: the project says more.
        let has_ticket = title.is_none_or(|title| to_camel_case(title) != input.ticket_ref);
        let ticket = if has_ticket {
            branch_part(&input.ticket_ref)
        } else {
            let project = self.projects().find_by_path(repo_path)?.map(|project| project.name);
            let folder = || std::path::Path::new(repo_path).file_name()?.to_str().map(str::to_owned);
            branch_part(&project.or_else(folder).unwrap_or_default())
        };
        let name = to_camel_case(input.branch_name.as_deref().or(title).unwrap_or(&input.ticket_ref));
        Ok(self
            .0
            .deps
            .config
            .branch_pattern
            .replace("{type}", input.branch_type.as_deref().unwrap_or(DEFAULT_BRANCH_TYPE))
            .replace("{ticket}", &ticket)
            .replace("{name}", &name))
    }

    /// The projects of a launch: the ones it names or its ticket tells, else the one of its channel.
    pub(super) fn launch_repo(&self, input: &CreateAgentInput) -> Result<LaunchRepo> {
        let found = self.projects().resolve_for_launch(input);
        if found.is_ok() || input.repos.is_some() || input.repo_path.is_some() {
            return found;
        }
        let channel = match &input.channel_id {
            Some(id) => self.store().get_channel(id)?,
            None => None,
        };
        match channel.and_then(|channel| channel.repo_path) {
            Some(repo_path) => self.projects().resolve_for_launch(&CreateAgentInput {
                repo_path: Some(repo_path),
                ..input.clone()
            }),
            None => found,
        }
    }

    /// The channel a launch joins, opened in its name when it gives none.
    pub(super) fn launch_channel(&self, input: &CreateAgentInput, repo_path: &str) -> Result<String> {
        let ticket_ref = Some(input.ticket_ref.as_str()).filter(|reference| !ticket_prefix(reference).is_empty());
        let title = input.title.as_deref().unwrap_or(&input.ticket_ref);
        self.channel_for_launch(input.channel_id.as_deref(), title, ticket_ref, repo_path)
    }

    /// The workflow of a launch, refused when its bricks do not follow each other.
    pub(super) fn launch_steps(&self, input: &CreateAgentInput) -> Result<Vec<PlannedStep>> {
        let catalogue = self.catalogue();
        let planned: Vec<PlannedStep> = input.steps.clone().unwrap_or_else(|| {
            let defaults = default_workflow(&catalogue, &self.0.deps.config.default_steps);
            defaults.into_iter().map(PlannedStep::from).collect()
        });
        let issues = workflow_issues(&catalogue, &brick_ids(&planned), &[]);
        if !issues.is_empty() {
            refuse!("parcours refusé : {}", "workflow refused: {}", issues.join(" ; "));
        }
        Ok(planned)
    }

    pub async fn launch(&self, input: CreateAgentInput) -> Result<AgentRecord> {
        let repo = self.launch_repo(&input)?;
        if let Some(channel_id) = &input.channel_id {
            self.store().require_channel(channel_id)?;
        }
        let planned = self.launch_steps(&input)?;
        let brick_ids = brick_ids(&planned);
        let start_index = match &input.start_at {
            None => 0,
            Some(start_at) => match brick_ids.iter().position(|brick_id| brick_id == start_at) {
                Some(index) => index,
                None => refuse!(
                    "startAt ({start_at}) ne figure pas dans le parcours",
                    "startAt ({start_at}) is not in the workflow"
                ),
            },
        };
        let mut needs_mr_url = false;
        let mut has_committing_step = false;
        for brick_id in &brick_ids {
            let brick = &self.brick(brick_id)?;
            needs_mr_url |= command_placeholders(brick.command.as_deref().unwrap_or_default()).contains(&"mrUrl");
            has_committing_step |= brick.requires_clean_tree;
        }
        if needs_mr_url && input.mr_url.is_none() {
            refuse!(
                "ce parcours relit une merge request : donne son lien dans mrUrl",
                "this workflow reviews a merge request: give its link in mrUrl"
            );
        }

        let in_place = input.in_place.unwrap_or(false);
        let request = WorkspaceRequest {
            repo_path: repo.path.clone(),
            base_branch: input.base_branch.clone().or_else(|| repo.base_branch.clone()),
            new_worktree_path: self.new_worktree_path(&[&input.ticket_ref])?,
            new_branch: self.new_branch_name(&input, &repo.path)?,
            branch: input.branch.clone(),
            // A base named at launch says where a branch found nowhere starts: the master chose
            // its name, often the same across several repositories.
            create_missing_branch: input.base_branch.is_some(),
            worktree_path: input.worktree_path.clone(),
            in_place,
            // Work that never commits (a review, an analysis) gets a folder, not a branch of its own.
            // So does work on a merge request whose branch is not known yet: the agent finds it and moves there.
            is_detached: input.branch.is_none()
                && input.worktree_path.is_none()
                && !in_place
                && (!has_committing_step || input.mr_url.is_some()),
        };
        // Work on several repositories that commits starts on its branch: left to find it, the agent
        // could read every repository at its base and miss the code of the merge request.
        if request.is_detached && has_committing_step && !repo.secondaries.is_empty() {
            refuse!(
                "ce parcours committe sur plusieurs dépôts : donne la branche de la merge request dans branch",
                "this workflow commits in several repositories: give the branch of the merge request in branch"
            );
        }
        let workspace = self
            .prepare_workspace(request, |reason| {
                tr!(
                    "préparation du dossier de travail impossible : {reason}",
                    "the working folder could not be prepared: {reason}"
                )
            })
            .await?;
        self.assert_folder_free(&workspace.path, None)?;
        self.trust(&workspace.repo_root);

        // Every folder opens before the agent exists: one that cannot leaves nothing behind.
        let mut secondaries: Vec<(&RepoView, Workspace)> = Vec::new();
        for secondary in &repo.secondaries {
            let prepared = self
                .prepare_extra_workspace(&input.ticket_ref, &workspace.branch, secondary, None)
                .await;
            match prepared {
                Ok(extra) => secondaries.push((secondary, extra)),
                Err(error) => {
                    discard_new_folders(&repo.path, &workspace, &secondaries).await?;
                    return Err(error);
                }
            }
        }

        // Two review passes asked for at launch are the first and the second, not twice the first.
        let mut steps = self.plan_steps(&[], &planned)?;
        for (index, step) in steps.iter_mut().enumerate() {
            match index.cmp(&start_index) {
                std::cmp::Ordering::Less => step.state = StepState::External,
                std::cmp::Ordering::Equal => step.state = StepState::Current,
                std::cmp::Ordering::Greater => {}
            }
        }
        let channel_id = self.launch_channel(&input, &repo.path)?;
        let created = self.store().create_agent(&NewAgent {
            title: input.title.clone().unwrap_or_else(|| input.ticket_ref.clone()),
            ticket_ref: input.ticket_ref,
            repo_path: repo.path.clone(),
            worktree_path: workspace.path.clone(),
            branch: workspace.branch.clone(),
            base_branch: workspace.base_branch.clone(),
            note: input.note,
            owns_worktree: workspace.is_created,
            mr_url: input.mr_url,
            channel_id: Some(channel_id.clone()),
            steps,
        });
        let agent = match created {
            Ok(agent) => agent,
            Err(error) => {
                discard_new_folders(&repo.path, &workspace, &secondaries).await?;
                return Err(error);
            }
        };
        // The agent exists from here on: what fails now is logged, and its session opens anyway,
        // since an agent shown at work without one would never move.
        let attached: Vec<Result<()>> = secondaries
            .iter()
            .map(|(secondary, extra)| self.record_extra_workspace(&agent.id, secondary, extra))
            .collect();
        let agent = self.store().require_agent(&agent.id)?;
        self.emit_channel(Some(&channel_id))?;
        let mut announcement = input.reason.clone().unwrap_or_else(|| {
            tr!(
                "Lancé avec le parcours par défaut.",
                "Launched with the default workflow."
            )
        });
        if !agent.workspaces.is_empty() {
            let names: Vec<&str> = std::iter::once(agent.repo_name.as_str())
                .chain(agent.workspaces.iter().map(|extra| extra.repo_name.as_str()))
                .collect();
            announcement.push('\n');
            announcement.push_str(&tr!("Dépôts : {}", "Repositories: {}", names.join(", ")));
        }
        let announced = self.post_card(MessageKind::Launch, &agent, &announcement);
        let followed = match agent.merge_requests.first() {
            Some(merge_request) => self.post_merge_request_card(
                &agent,
                vec![merge_request.url.clone()],
                &tr!("{} travaille sur cette MR.", "{} works on this MR.", agent.ticket_ref),
            ),
            None => Ok(()),
        };
        let installing = self
            .projects()
            .find_by_path(&repo.path)
            .and_then(|project| self.start_setup(&agent.id, project.as_ref(), &workspace));
        let installing_secondaries = secondaries
            .iter()
            .map(|(secondary, extra)| self.start_setup(&agent.id, Some(secondary), extra).map(|_| ()));
        let failures: Vec<_> = [announced, followed, installing.map(|_| ())]
            .into_iter()
            .chain(attached)
            .chain(installing_secondaries)
            .filter_map(Result::err)
            .collect();
        for error in failures {
            tracing::error!(
                "{}",
                tr!("lancement de {} : {error}", "launch of {}: {error}", agent.ticket_ref)
            );
        }
        // A session that cannot open leaves the agent blocked, with the reason and a way to resume:
        // its folder and its workflow are ready, only Claude Code is missing.
        self.open_step_session_safely(&agent.id)?;
        self.store().require_agent(&agent.id)
    }
}
