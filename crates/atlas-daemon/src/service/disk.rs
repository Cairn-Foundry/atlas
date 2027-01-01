// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Atlas leaves on disk: the folders of the agents that are over are removed, and made again at
//! the same place when one of them goes back to work.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{MutexGuard, PoisonError};

use chrono::Duration;
use foundry_git::WorkspaceRequest;

use crate::clock::parse_iso;
use crate::error::{Error, Result, refuse};
use crate::language::tr;
use crate::store::AgentRecord;

use super::workspaces::{WORKTREES_DIR, workspace_error_text};
use super::{AgentService, blocking, captures};

/// An archiving is easy to take back: the folder waits a little before it goes.
const KEPT_FOR_MINUTES: i64 = 60;
/// A folder no agent knows may be the one of a launch under way.
const STRAY_AFTER: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

fn folders_of(agent: &AgentRecord) -> impl Iterator<Item = &str> {
    let others = agent
        .workspaces
        .iter()
        .map(|workspace| workspace.worktree_path.as_str());
    std::iter::once(agent.worktree_path.as_str()).chain(others)
}

/// Best effort: a folder that could not go is tried again at the next pass.
async fn discard(path: String) -> Result<()> {
    let folder = path.clone();
    if let Err(error) = blocking(move || foundry_git::discard_unused_worktree(&path)).await? {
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

fn remove(path: &Path) -> std::io::Result<()> {
    if path.is_dir() && !path.is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// The entries of a folder, none when it is not there.
fn entries(folder: &Path) -> Vec<PathBuf> {
    let read = std::fs::read_dir(folder).into_iter().flatten().flatten();
    read.map(|entry| entry.path()).collect()
}

fn is_named(path: &Path, names: &HashSet<String>) -> bool {
    path.file_name()
        .is_some_and(|name| names.contains(&*name.to_string_lossy()))
}

/// Removes these files, each on its own: one that resists keeps none of the others.
async fn remove_all(paths: Vec<PathBuf>) -> Result<()> {
    blocking(move || {
        for path in paths {
            if let Err(error) = remove(&path) {
                tracing::warn!("{}: {error}", path.display());
            }
        }
    })
    .await
}

impl AgentService {
    /// Whether this folder is a worktree Atlas made: the others are never removed.
    fn is_own_worktree(&self, path: &str) -> bool {
        let own = std::fs::canonicalize(self.0.deps.home.join(WORKTREES_DIR)).ok();
        let parent = Path::new(path).parent();
        own.is_some() && parent.and_then(|parent| std::fs::canonicalize(parent).ok()) == own
    }

    /// Whether nobody works with this agent any more, for long enough.
    fn is_over(&self, agent: &AgentRecord) -> bool {
        let kept_for = Duration::minutes(KEPT_FOR_MINUTES);
        let is_old = |at: &str| parse_iso(at).is_some_and(|at| self.now() - at >= kept_for);
        agent.archived_at.as_deref().is_some_and(is_old)
            && is_old(&agent.updated_at)
            && !self.has_live_session(&agent.id)
            && !self.is_environment_open(&agent.id)
    }

    /// Removes what the agents and the channels that are over left on disk. A folder with work found
    /// nowhere else stays.
    pub async fn tidy_disk(&self) -> Result<()> {
        let alone = self.0.folders.lock().await;
        let agents = self.store().list_agents(true)?;
        for agent in agents.iter().filter(|agent| self.is_over(agent)) {
            for path in folders_of(agent) {
                if !self.is_own_worktree(path) || !Path::new(path).exists() {
                    continue;
                }
                // Asked each time: another agent may have taken the folder over since.
                let current = self.store().list_agents(true)?;
                let mut users = current
                    .iter()
                    .filter(|other| folders_of(other).any(|other| other == path));
                if users.all(|other| self.is_over(other)) {
                    *self.leaving() = Some(path.to_owned());
                    let discarded = discard(path.to_owned()).await;
                    *self.leaving() = None;
                    discarded?;
                }
            }
            self.tidy_agent_files(agent).await?;
        }
        self.discard_stray_worktrees().await?;
        drop(alone);
        self.forget_channel_files().await
    }

    /// Every session writes its files again, and the captures are shown as long as the channel is.
    async fn tidy_agent_files(&self, agent: &AgentRecord) -> Result<()> {
        let dir = self.0.deps.home.join("agents").join(&agent.id);
        if !self.is_over(&self.store().require_agent(&agent.id)?) {
            return Ok(());
        }
        if agent.channel.is_none() {
            self.store().forget_captures(&agent.id)?;
            let dir = dir.exists().then_some(dir);
            return remove_all(dir.into_iter().collect()).await;
        }
        let mut files = entries(&dir);
        files.retain(|path| !path.ends_with(captures::DIR));
        remove_all(files).await
    }

    /// The worktrees no agent knows: those of a launch that did not reach its end.
    async fn discard_stray_worktrees(&self) -> Result<()> {
        let names = self.store().known_worktrees()?;
        let names: HashSet<String> = names
            .iter()
            .filter_map(|path| Some(Path::new(path).file_name()?.to_string_lossy().into_owned()))
            .collect();
        for path in entries(&self.0.deps.home.join(WORKTREES_DIR)) {
            let made_at = std::fs::metadata(path.join(".git")).and_then(|file| file.modified());
            let is_old = made_at.is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= STRAY_AFTER));
            if is_old && !is_named(&path, &names) {
                discard(path.to_string_lossy().into_owned()).await?;
            }
        }
        Ok(())
    }

    /// The prompts of the channels and of the discussions that were deleted.
    async fn forget_channel_files(&self) -> Result<()> {
        let known = self.store().known_channels()?;
        let mut left = entries(&self.0.deps.home.join("orchestrator").join("channels"));
        left.retain(|path| !is_named(path, &known));
        remove_all(left).await
    }

    fn leaving(&self) -> MutexGuard<'_, Option<String>> {
        self.0.leaving.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a folder of the agent went, or is going now.
    pub(super) fn are_folders_away(&self, agent: &AgentRecord) -> bool {
        let leaving = self.leaving().clone();
        folders_of(agent)
            .any(|path| self.is_own_worktree(path) && (leaving.as_deref() == Some(path) || !Path::new(path).exists()))
    }

    /// Does what the session of an agent needs from git before it opens: its folders made again, and
    /// the commit its last review read looked for. Then goes on with what needed it. A failure
    /// reaches the user: nobody waits for the answer.
    pub(super) fn prepare_session(
        &self,
        agent_id: &str,
        then: impl FnOnce(&AgentService) -> Result<()> + Send + 'static,
    ) {
        let (service, agent_id) = (self.clone(), agent_id.to_owned());
        tokio::spawn(async move {
            let prepared = match service.make_folders_again(&agent_id).await {
                Ok(()) => service.check_reviewed_head(&agent_id).await,
                Err(error) => Err(error),
            };
            let outcome = prepared.and_then(|()| then(&service));
            service.checked_heads().remove(&agent_id);
            if let Err(error) = outcome
                && let Err(error) = service.report_session_failure(&agent_id, &error)
            {
                tracing::error!("{error}");
            }
        });
    }

    async fn make_folders_again(&self, agent_id: &str) -> Result<()> {
        let _alone = self.0.folders.lock().await;
        let agent = self.store().require_agent(agent_id)?;
        let main = (
            self.projects().find_by_path(&agent.repo_path)?,
            &agent.repo_path,
            &agent.worktree_path,
            &agent.branch,
            &agent.base_branch,
        );
        let mut folders = vec![main];
        for extra in &agent.workspaces {
            folders.push((
                Some(self.project_of(extra)?),
                &extra.repo_path,
                &extra.worktree_path,
                &extra.branch,
                &extra.base_branch,
            ));
        }
        for (project, repo_path, path, branch, base_branch) in folders {
            if !self.is_own_worktree(path) || Path::new(path).exists() {
                continue;
            }
            // At the same place: Claude Code finds a conversation by the folder it was held in.
            let request = WorkspaceRequest {
                repo_path: repo_path.clone(),
                base_branch: Some(base_branch.clone()).filter(|base| !base.is_empty()),
                new_worktree_path: path.clone(),
                branch: Some(branch.clone()).filter(|branch| !branch.is_empty()),
                create_missing_branch: true,
                is_detached: branch.is_empty(),
                ..WorkspaceRequest::default()
            };
            let workspace = self
                .prepare_workspace(request, |failure| {
                    tr!(
                        "le dossier de travail n'a pas pu être recréé : {failure}",
                        "the working folder could not be made again: {failure}"
                    )
                })
                .await?;
            if workspace.path != *path {
                refuse!(
                    "{branch} est ouverte dans un autre dossier : {}",
                    "{branch} is open in another folder: {}",
                    workspace.path
                );
            }
            self.start_setup(agent_id, project.as_ref(), &workspace)?;
        }
        Ok(())
    }

    fn report_session_failure(&self, agent_id: &str, error: &Error) -> Result<()> {
        let agent = self.block_on_failure(agent_id, error)?;
        self.tell_session_failed(agent, error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::AgentStatus;
    use crate::testing::{Env, git, settle};

    async fn tidy(env: &Env) {
        env.service.tidy_disk().await.expect("tidy");
    }

    /// An agent that committed its work, archived for longer than its folder waits.
    async fn archived(env: &Env) -> AgentRecord {
        let agent = env.launch_with(&["implementation"]).await;
        let folder = Path::new(&agent.worktree_path);
        git(folder, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
        env.service.archive(&agent.id).expect("archive");
        env.clock.advance_minutes(61);
        env.agent(&agent.id)
    }

    #[tokio::test]
    async fn removes_the_folder_of_an_archived_agent_after_a_while_and_keeps_its_branch() {
        let env = Env::new();
        let agent = env.launch_with(&["implementation"]).await;
        let (folder, files) = (Path::new(&agent.worktree_path), env.home.join("agents").join(&agent.id));
        git(folder, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
        std::fs::create_dir_all(files.join(captures::DIR)).expect("captures");
        env.clock.advance_minutes(120);
        tidy(&env).await;
        assert!(folder.exists(), "it is still on the board");

        env.service.archive(&agent.id).expect("archive");
        tidy(&env).await;
        assert!(folder.exists(), "the archiving may be taken back");

        env.clock.advance_minutes(61);
        tidy(&env).await;
        assert!(!folder.exists());
        git(
            &env.repo,
            &["rev-parse", "--verify", &format!("refs/heads/{}", agent.branch)],
        );
        assert_eq!(entries(&files), [files.join(captures::DIR)]);
    }

    #[tokio::test]
    async fn keeps_a_folder_with_work_that_is_not_committed_or_that_another_agent_uses() {
        let env = Env::new();
        let agent = archived(&env).await;
        let draft = Path::new(&agent.worktree_path).join("draft.txt");
        std::fs::write(&draft, "draft").expect("draft");
        tidy(&env).await;
        assert!(draft.exists());
        std::fs::remove_file(&draft).expect("removed");

        let next = env.launch_with(&["implementation"]).await;
        assert_eq!(next.worktree_path, agent.worktree_path, "the branch is open there");
        env.clock.advance_minutes(61);
        tidy(&env).await;
        assert!(Path::new(&agent.worktree_path).exists());
    }

    #[tokio::test]
    async fn never_removes_a_folder_atlas_did_not_make() {
        let env = Env::new();
        let agent = env
            .launch(crate::contract::CreateAgentInput {
                in_place: Some(true),
                ..env.launch_input()
            })
            .await;
        env.service.archive(&agent.id).expect("archive");
        env.clock.advance_minutes(61);
        tidy(&env).await;
        assert!(env.repo.join(".git").exists());
    }

    #[tokio::test]
    async fn makes_the_folder_again_at_the_same_place_for_an_agent_that_goes_back_to_work() {
        let env = Env::new();
        let agent = archived(&env).await;
        tidy(&env).await;
        assert!(!Path::new(&agent.worktree_path).exists());

        let sessions = env.terminals.count();
        env.service.restore(&agent.id).expect("restore");
        env.service.send_to_agent(&agent.id, "Encore un détail").expect("send");
        assert_eq!(env.terminals.count(), sessions, "not before its folder is there");
        for _ in 0..40 {
            settle().await;
            if env.terminals.count() > sessions {
                break;
            }
        }
        assert_eq!(env.terminals.last().request.cwd, agent.worktree_path);
        let folder = Path::new(&agent.worktree_path);
        assert_eq!(git(folder, &["log", "-1", "--format=%s"]), "work");
        assert_eq!(git(folder, &["branch", "--show-current"]), agent.branch);
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
    }

    #[tokio::test]
    async fn opens_no_session_in_a_folder_that_is_being_removed() {
        let env = Env::new();
        let agent = archived(&env).await;
        env.service.restore(&agent.id).expect("restore");
        assert!(!env.service.are_folders_away(&agent));
        *env.service.leaving() = Some(agent.worktree_path.clone());
        assert!(env.service.are_folders_away(&agent));
    }

    #[tokio::test]
    async fn removes_an_old_worktree_no_agent_knows_and_the_files_of_a_deleted_channel() {
        let env = Env::new();
        let agent = env.launch_with(&["implementation"]).await;
        let dir = Path::new(&agent.worktree_path)
            .parent()
            .expect("worktrees")
            .to_path_buf();
        let stray = |name: &str| {
            let path = dir.join(name);
            git(&env.repo, &["worktree", "add", "--detach", &path.to_string_lossy()]);
            path
        };
        let (old, recent) = (stray("old"), stray("recent"));
        let made_at = std::time::SystemTime::now() - 2 * STRAY_AFTER;
        for path in [&old, &PathBuf::from(&agent.worktree_path)] {
            let file = std::fs::File::options().write(true).open(path.join(".git"));
            file.expect("open").set_modified(made_at).expect("older");
        }
        let prompts = env.home.join("orchestrator").join("channels");
        let channel = agent.channel.as_ref().expect("channel").id.clone();
        for id in [channel.as_str(), "deleted"] {
            std::fs::create_dir_all(prompts.join(id)).expect("prompts");
        }

        tidy(&env).await;
        assert!(!old.exists() && recent.exists() && Path::new(&agent.worktree_path).exists());
        assert_eq!(entries(&prompts), [prompts.join(channel)]);
    }
}
