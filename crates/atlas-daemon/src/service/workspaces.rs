// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The folders agents work in: worktrees prepared at launch, switched or added along the way.

use foundry_git::{Workspace, WorkspaceError, WorkspaceRequest};
use uuid::Uuid;

use crate::claude::trust_repository;
use crate::contract::{AgentStatus, MessageAction, MessageKind, RepoView, StepState};
use crate::error::{Error, Result, refuse};
use crate::language::tr;
use crate::store::{AgentPatch, AgentRecord, ExtraWorkspace, StepPatch};
use crate::text::slugify;

use super::{AgentService, Alert, blocking};

pub(super) const WORKTREES_DIR: &str = "worktrees";
const WORKTREE_SUFFIX_CHARS: usize = 6;

/// What git refused, in the language in service: the crate that finds the folders is shared with
/// other programs and words its errors once.
pub(super) fn workspace_error_text(error: &WorkspaceError) -> String {
    match error {
        WorkspaceError::MainWorktreeDetached => tr!(
            "le dossier principal du projet n'est sur aucune branche",
            "the main folder of the project is on no branch"
        ),
        WorkspaceError::MainWorktreeOnOtherBranch { actual, wanted } => tr!(
            "le dossier principal est sur {actual}, pas sur {wanted}",
            "the main folder is on {actual}, not on {wanted}"
        ),
        WorkspaceError::NotAWorktree { path } => tr!(
            "{path} n'est pas un worktree de ce projet",
            "{path} is not a worktree of this project"
        ),
        WorkspaceError::WorktreeDetached { path } => tr!("{path} n'est sur aucune branche", "{path} is on no branch"),
        WorkspaceError::WorktreeOnOtherBranch { path, actual, wanted } => tr!(
            "{path} est sur {actual}, pas sur {wanted}",
            "{path} is on {actual}, not on {wanted}"
        ),
        WorkspaceError::WorktreeIsMain => tr!(
            "ce chemin est le dossier principal du projet",
            "this path is the main folder of the project"
        ),
        WorkspaceError::BranchOpenInMain { branch } => tr!(
            "{branch} est ouverte dans le dossier principal du projet",
            "{branch} is open in the main folder of the project"
        ),
        WorkspaceError::BranchNotFound { branch } => tr!(
            "la branche {branch} n'existe ni dans le dépôt ni sur origin",
            "the branch {branch} exists neither in the repository nor on origin"
        ),
        WorkspaceError::InvalidBranchName { branch } => {
            tr!("nom de branche invalide : {branch}", "invalid branch name: {branch}")
        }
        // A git command that failed, in git's own words, and whatever the crate adds later.
        _ => error.to_string(),
    }
}

/// A git refusal in the words of Atlas: what the user must ask for when the main folder is involved.
fn describe_workspace_error(error: &WorkspaceError) -> String {
    let what = workspace_error_text(error);
    match error {
        WorkspaceError::MainWorktreeOnOtherBranch { .. } => tr!(
            "{what} : Atlas n'y change pas de branche",
            "{what}: Atlas does not change branch there"
        ),
        WorkspaceError::WorktreeIsMain => tr!(
            "{what} : l'utilisateur doit le demander explicitement (inPlace)",
            "{what}: the user must explicitly ask for it (inPlace)"
        ),
        WorkspaceError::BranchOpenInMain { .. } => tr!(
            "{what} : l'utilisateur doit demander explicitement d'y travailler (inPlace)",
            "{what}: the user must explicitly ask to work there (inPlace)"
        ),
        _ => what,
    }
}

/// Removes a folder Atlas made and no longer uses. What git refuses is logged and never stops the
/// caller: the folder only stays on disk.
pub(super) async fn discard_workspace(repo_path: String, path: String, branch: String) -> Result<()> {
    let folder = path.clone();
    if let Err(error) = blocking(move || foundry_git::discard_workspace(&repo_path, &path, &branch)).await? {
        tracing::warn!(
            "{}",
            tr!(
                "dossier {folder} non retiré : {}",
                "folder {folder} not removed: {}",
                workspace_error_text(&error)
            )
        );
    }
    Ok(())
}

/// Removes the folders just made for an agent that will not use them: nobody would ever find them.
pub(super) async fn discard_new_folders(
    main_path: &str,
    main: &Workspace,
    secondaries: &[(&RepoView, Workspace)],
) -> Result<()> {
    let folders =
        std::iter::once((main_path, main)).chain(secondaries.iter().map(|(repo, extra)| (repo.path.as_str(), extra)));
    for (repo_path, folder) in folders {
        if folder.is_created {
            discard_workspace(repo_path.to_owned(), folder.path.clone(), folder.branch.clone()).await?;
        }
    }
    Ok(())
}

fn extra_workspace(repo: &RepoView, workspace: &Workspace) -> ExtraWorkspace {
    ExtraWorkspace {
        repo_name: repo.name.clone(),
        repo_path: repo.path.clone(),
        worktree_path: workspace.path.clone(),
        branch: workspace.branch.clone(),
        base_branch: workspace.base_branch.clone(),
    }
}

impl AgentService {
    pub(super) fn new_worktree_path(&self, name_parts: &[&str]) -> Result<String> {
        let dir = self.0.deps.home.join(WORKTREES_DIR);
        std::fs::create_dir_all(&dir)?;
        // As git will report it: two agents are kept apart by comparing these paths. Not on Windows,
        // where the resolved form is a verbatim path git and cmd.exe do not take.
        let dir = if cfg!(windows) {
            dir
        } else {
            std::fs::canonicalize(&dir)?
        };
        let suffix: String = Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(WORKTREE_SUFFIX_CHARS)
            .collect();
        let mut parts: Vec<String> = name_parts.iter().map(|part| slugify(part)).collect();
        parts.push(suffix);
        Ok(dir.join(parts.join("-")).to_string_lossy().into_owned())
    }

    /// Prepares a workspace; a git failure becomes a refusal worded by `describe_failure`.
    pub(super) async fn prepare_workspace(
        &self,
        request: WorkspaceRequest,
        describe_failure: impl FnOnce(&str) -> String,
    ) -> Result<Workspace> {
        self.read_remotes([request.repo_path.clone()].into()).await?;
        blocking(move || foundry_git::prepare_workspace(&request))
            .await?
            .map_err(|error| Error::refusal(describe_failure(describe_workspace_error(&error).trim())))
    }

    /// Two agents never share a folder: refuses `path` when another active agent works there, as its main folder or a second one.
    pub(super) fn assert_folder_free(&self, path: &str, agent_id: Option<&str>) -> Result<()> {
        let occupant = self.store().list_agents(false)?.into_iter().find(|other| {
            Some(other.id.as_str()) != agent_id
                && other.status != AgentStatus::Done
                && (other.worktree_path == path
                    || other.workspaces.iter().any(|workspace| workspace.worktree_path == path))
        });
        if let Some(occupant) = occupant {
            refuse!(
                "{} travaille déjà dans {path} : deux agents ne partagent pas un dossier",
                "{} already works in {path}: two agents do not share a folder",
                occupant.ticket_ref
            );
        }
        Ok(())
    }

    pub(super) fn trust(&self, repo_root: &str) {
        if let Err(error) = trust_repository(repo_root, &self.0.deps.claude_state_path) {
            tracing::warn!(
                "{}",
                tr!(
                    "dépôt {repo_root} non marqué de confiance pour Claude Code : {error}",
                    "repository {repo_root} not marked as trusted for Claude Code: {error}"
                )
            );
        }
    }

    pub(super) async fn dirty_folders(&self, agent: &AgentRecord) -> Result<Vec<String>> {
        let folders: Vec<String> = std::iter::once(&agent.worktree_path)
            .chain(agent.workspaces.iter().map(|workspace| &workspace.worktree_path))
            .cloned()
            .collect();
        blocking(move || {
            folders
                .into_iter()
                .filter(|folder| !foundry_git::is_tree_clean(folder))
                .collect()
        })
        .await
    }

    /// Moves the agent onto an existing branch it found itself, typically the source branch of the
    /// merge request it must fix: nobody could name that branch when the agent was launched. The
    /// folder it leaves is removed if Atlas made it and nothing was done there.
    pub async fn work_on_branch(&self, agent_id: &str, branch: &str, base_branch: Option<&str>) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        self.require_current(&agent)?;
        if agent.branch == branch {
            return Ok(format!("You are already on {branch}, in {}.", agent.worktree_path));
        }
        // Without a branch every folder is detached and they all move together; on a branch, the
        // second repositories already hold work under its name.
        if !agent.branch.is_empty() && !agent.workspaces.is_empty() {
            refuse!(
                "impossible de changer de branche une fois un second dépôt ouvert",
                "the branch cannot change once a second repository is open"
            );
        }
        let project = self.projects().find_by_path(&agent.repo_path)?;
        let request = WorkspaceRequest {
            repo_path: agent.repo_path.clone(),
            base_branch: base_branch
                .map(str::to_owned)
                .or_else(|| project.as_ref().and_then(|repo| repo.base_branch.clone())),
            new_worktree_path: self.new_worktree_path(&[&agent.ticket_ref])?,
            new_branch: branch.to_owned(),
            branch: Some(branch.to_owned()),
            ..WorkspaceRequest::default()
        };
        let workspace = self
            .prepare_workspace(request, |reason| {
                tr!("impossible de s'installer sur {branch} : {reason}. work_on_branch ne prend qu'une branche qui existe déjà.", "could not settle on {branch}: {reason}. work_on_branch only takes a branch that already exists.")
            })
            .await?;
        let others: Vec<RepoView> = agent
            .workspaces
            .iter()
            .map(|extra| self.project_of(extra))
            .collect::<Result<_>>()?;
        let mut secondaries: Vec<(&RepoView, Workspace)> = Vec::new();
        let mut opened = self.assert_folder_free(&workspace.path, Some(agent_id));
        for other in &others {
            if opened.is_err() {
                break;
            }
            opened = self
                .prepare_extra_workspace(&agent.ticket_ref, &workspace.branch, other, Some(agent_id))
                .await
                .map(|extra| secondaries.push((other, extra)));
        }
        if let Err(error) = opened {
            discard_new_folders(&agent.repo_path, &workspace, &secondaries).await?;
            return Err(error);
        }
        // Read again past the fetch: a workflow change meanwhile may have made another step current.
        let agent = self.store().require_agent(agent_id)?;

        if agent.owns_worktree {
            discard_workspace(
                agent.repo_path.clone(),
                agent.worktree_path.clone(),
                agent.branch.clone(),
            )
            .await?;
        }
        // Atlas made each of them: a folder without a branch is always a new one.
        for left in &agent.workspaces {
            discard_workspace(left.repo_path.clone(), left.worktree_path.clone(), left.branch.clone()).await?;
        }
        for (other, extra) in &secondaries {
            self.trust(&extra.repo_root);
            self.store().move_workspace(agent_id, &extra_workspace(other, extra))?;
        }
        // The sessions of the folder it leaves cannot be resumed from another one.
        self.store().retire_sessions(agent_id)?;
        for step in agent
            .steps
            .iter()
            .filter(|candidate| candidate.state == StepState::Current)
        {
            self.store().update_step(
                &step.id,
                StepPatch {
                    session_id: Some(None),
                    ..StepPatch::default()
                },
            )?;
        }
        let moved = self.update(
            agent_id,
            AgentPatch {
                worktree_path: Some(workspace.path.clone()),
                branch: Some(workspace.branch.clone()),
                base_branch: Some(base_branch.map_or_else(|| workspace.base_branch.clone(), str::to_owned)),
                owns_worktree: Some(workspace.is_created),
                stop_blocks: Some(0),
                ..AgentPatch::default()
            },
        )?;
        self.post_card(
            MessageKind::Decision,
            &moved,
            &tr!(
                "L'agent s'installe sur la branche {branch}, qu'il a trouvée lui-même.",
                "The agent settles on the branch {branch}, which it found itself."
            ),
        )?;
        self.start_setup(agent_id, project.as_ref(), &workspace)?;
        for (other, extra) in &secondaries {
            self.start_setup(agent_id, Some(other), extra)?;
        }
        self.move_to_new_session(agent_id, &format!("moved to {branch}"))?;
        Ok(format!(
            "Atlas settles you in {}, on {branch}. This session is about to close and the step resumes there in a new session: end without any other action.",
            workspace.path
        ))
    }

    /// The folder of an agent's work in another project, on the branch of that work: taken over when
    /// it exists there, else started from the project's base. An empty branch gives a folder without one.
    pub(super) async fn prepare_extra_workspace(
        &self,
        ticket_ref: &str,
        branch: &str,
        repo: &RepoView,
        agent_id: Option<&str>,
    ) -> Result<Workspace> {
        let is_detached = branch.is_empty();
        let request = WorkspaceRequest {
            repo_path: repo.path.clone(),
            base_branch: repo.base_branch.clone(),
            new_worktree_path: self.new_worktree_path(&[ticket_ref, &repo.name])?,
            new_branch: branch.to_owned(),
            branch: (!is_detached).then(|| branch.to_owned()),
            create_missing_branch: true,
            is_detached,
            ..WorkspaceRequest::default()
        };
        let workspace = self
            .prepare_workspace(request, |failure| {
                tr!(
                    "préparation du dossier dans {} impossible : {failure}",
                    "the folder in {} could not be prepared: {failure}",
                    repo.name
                )
            })
            .await?;
        if let Err(error) = self.assert_folder_free(&workspace.path, agent_id) {
            if workspace.is_created {
                discard_workspace(repo.path.clone(), workspace.path.clone(), workspace.branch.clone()).await?;
            }
            return Err(error);
        }
        Ok(workspace)
    }

    /// Attaches a folder in another project to an agent; its dependencies are left to the caller.
    pub(super) fn record_extra_workspace(&self, agent_id: &str, repo: &RepoView, workspace: &Workspace) -> Result<()> {
        self.trust(&workspace.repo_root);
        self.store().add_workspace(agent_id, &extra_workspace(repo, workspace))
    }

    /// The project of a second folder, as that folder tells it when the user has removed it since.
    pub(super) fn project_of(&self, extra: &ExtraWorkspace) -> Result<RepoView> {
        Ok(self
            .projects()
            .find_by_path(&extra.repo_path)?
            .unwrap_or_else(|| RepoView {
                name: extra.repo_name.clone(),
                path: extra.repo_path.clone(),
                ticket_prefixes: Vec::new(),
                base_branch: Some(extra.base_branch.clone()),
                notes: Vec::new(),
                setup: None,
                preview: None,
            }))
    }

    /// Opens a second project to an agent whose work spans two repositories: a worktree on the same
    /// branch name, so the review reads both and the ship opens one merge request per project.
    pub async fn request_repo(&self, agent_id: &str, repo_name: &str, reason: &str) -> Result<String> {
        let agent = self.store().require_agent(agent_id)?;
        self.require_not_delivered(&agent)?;
        let Some(repo) = self.projects().find_by_reference(repo_name)? else {
            let text = tr!(
                "L'agent qui travaille sur {} a besoin d'un autre dépôt, {repo_name}, qui n'est pas un projet déclaré. Donnez son chemin à l'orchestrateur pour l'ajouter.",
                "The agent working on {} needs another repository, {repo_name}, which is not a declared project. Give its path to the orchestrator to add it.",
                agent.ticket_ref
            );
            let alert = Alert::new(MessageKind::RepoUndeclared, vec![MessageAction::Session]).with_detail(repo_name);
            self.alert_user(&text, Some(&agent), alert)?;
            let names: Vec<String> = self
                .projects()
                .list()?
                .into_iter()
                .map(|candidate| candidate.name)
                .collect();
            refuse!(
                "projet inconnu : {repo_name}. Projets déclarés : {}. L'utilisateur est prévenu : appelle ask_user, puis rappelle request_repo quand il a ajouté le projet.",
                "unknown project: {repo_name}. Declared projects: {}. The user is told: call ask_user, then call request_repo again once he has added the project.",
                if names.is_empty() {
                    tr!("aucun", "none")
                } else {
                    names.join(", ")
                }
            );
        };
        if agent.branch.is_empty() {
            refuse!(
                "tu n'as pas de branche : appelle d'abord work_on_branch si ce travail doit modifier du code",
                "you have no branch: call work_on_branch first if this work must change code"
            );
        }
        let known = if repo.path == agent.repo_path {
            Some(&agent.worktree_path)
        } else {
            agent
                .workspaces
                .iter()
                .find(|workspace| workspace.repo_path == repo.path)
                .map(|workspace| &workspace.worktree_path)
        };
        if let Some(known) = known {
            return Ok(format!("You already work in this project: {known}."));
        }

        let workspace = self
            .prepare_extra_workspace(&agent.ticket_ref, &agent.branch, &repo, Some(agent_id))
            .await?;
        self.record_extra_workspace(agent_id, &repo, &workspace)?;
        let updated = self.update(agent_id, AgentPatch::default())?;
        self.post_card(
            MessageKind::Decision,
            &updated,
            &tr!(
                "Dépôt {} ouvert à l'agent, à sa demande : {reason}",
                "Repository {} opened to the agent, at its request: {reason}",
                repo.name
            ),
        )?;
        let setup = self.start_setup(agent_id, Some(&repo), &workspace)?;
        let mut sentences = vec![format!(
            "Folder ready: {}, branch {} (base {}).",
            workspace.path, workspace.branch, workspace.base_branch
        )];
        if let Some(setup) = setup {
            sentences.push(format!(
                "Atlas is installing the dependencies there ({}), log in {}: do not install them yourself, wait for the end of this log before building.",
                setup.command, setup.log_path
            ));
        }
        sentences.push(
            "Work there as in your main folder: same rules, commits before closing the step, nothing pushed before the Ship.".to_owned(),
        );
        sentences.push(
            "The review will read both repositories together and the Ship will open one merge request per repository."
                .to_owned(),
        );
        Ok(sentences.join(" "))
    }
}
