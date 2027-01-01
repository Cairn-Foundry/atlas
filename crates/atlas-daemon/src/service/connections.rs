// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The accounts the user connected with a token, on Jira and on the forges, and what goes wrong
//! with them.

use std::collections::{BTreeSet, HashMap};
use std::sync::{MutexGuard, PoisonError};

use atlas_link::settings::{ISSUES, ON};

use crate::contract::{ForgeAccountInput, ForgeAccountView, JiraInput, JiraView, SettingInput, SettingScope};
use crate::error::Result;
use crate::forge::{ForgeAccount, ForgeAccounts, ForgeProject, UNAUTHORIZED};
use crate::jira::{JiraConnection, JiraConnections};
use crate::language::tr;
use crate::store::{AgentRecord, MessageExtras};

use super::{AgentService, blocking};

fn repos_of(agent: &AgentRecord) -> impl Iterator<Item = &String> {
    let others = agent.workspaces.iter().map(|workspace| &workspace.repo_path);
    std::iter::once(&agent.repo_path).chain(others)
}

impl AgentService {
    fn connection_problems(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.0
            .connection_problems
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells the user once of a server that stops answering, not at each reading. `server` is
    /// its address or its host.
    pub(super) fn report_connection(&self, server: &str, problem: String) -> Result<()> {
        let is_new = self
            .connection_problems()
            .insert(server.to_owned(), problem.clone())
            .is_none();
        if is_new {
            self.post_message(&problem, None, MessageExtras::default())?;
        }
        Ok(())
    }

    pub(super) fn settle_connection(&self, server: &str) {
        self.connection_problems().remove(server);
    }

    pub(super) fn jira_connections(&self) -> Result<JiraConnections> {
        JiraConnections::read(&self.0.deps.home)
    }

    /// The Jira sites, as the settings show them.
    pub fn jira_views(&self) -> Result<Vec<JiraView>> {
        let connections = self.jira_connections()?;
        let problems = self.connection_problems();
        let views = connections.list().iter().map(|connection| JiraView {
            site: connection.site.clone(),
            account: connection.account.clone(),
            problem: problems.get(&connection.site).cloned(),
        });
        Ok(views.collect())
    }

    /// Connects a Jira once it answered, in place of the account its site had, and follows its
    /// issues: that is what the user connects it for.
    pub async fn connect_jira(&self, input: JiraInput) -> Result<()> {
        let connection = blocking(move || JiraConnection::open(&input)).await??;
        self.settle_connection(&connection.site);
        self.jira_connections()?.keep(connection, &self.0.deps.home)?;
        self.set_setting(&SettingInput {
            key: ISSUES.to_owned(),
            value: Some(ON.to_owned()),
            scope: SettingScope::Everywhere,
        })?;
        let service = self.clone();
        tokio::spawn(async move {
            if let Err(error) = service.poll_issues().await {
                tracing::error!("{}", tr!("tickets : {error}", "issues: {error}"));
            }
        });
        Ok(())
    }

    /// Forgets the token of a Jira. The tasks that came from it stay.
    pub fn disconnect_jira(&self, site: &str) -> Result<()> {
        self.settle_connection(site);
        self.jira_connections()?.forget(site, &self.0.deps.home)
    }

    pub(super) fn forge_accounts(&self) -> Result<ForgeAccounts> {
        ForgeAccounts::read(&self.0.deps.home)
    }

    pub fn forge_views(&self) -> Result<Vec<ForgeAccountView>> {
        let accounts = self.forge_accounts()?;
        let problems = self.connection_problems();
        let views = accounts.list().iter().map(|account| ForgeAccountView {
            forge: account.forge,
            host: account.host().to_owned(),
            account: account.account.clone(),
            problem: problems.get(account.host()).cloned(),
        });
        Ok(views.collect())
    }

    /// Connects a forge once it answered, in place of the account its host had.
    pub async fn connect_forge(&self, input: ForgeAccountInput) -> Result<()> {
        let account = blocking(move || ForgeAccount::open(&input)).await??;
        self.settle_connection(account.host());
        self.forge_accounts()?.keep(account, &self.0.deps.home)
    }

    /// Forgets the token of a forge: `gh` and `glab` take over when they are signed in.
    pub fn disconnect_forge(&self, host: &str) -> Result<()> {
        self.settle_connection(host);
        self.forge_accounts()?.forget(host, &self.0.deps.home)
    }

    /// Takes note of what a reading of a project on its forge came to. Only a token turned down is
    /// told: the rest may be one project, or pass.
    pub(super) fn note_forge_answer<T>(
        &self,
        project: &ForgeProject,
        answer: std::result::Result<T, String>,
    ) -> Result<Option<T>> {
        match answer {
            Ok(answer) => {
                self.settle_connection(&project.host);
                Ok(Some(answer))
            }
            Err(error) => {
                tracing::warn!("{} : {error}", project.path);
                let is_connected = self.forge_accounts()?.of(&project.host).is_some();
                if is_connected && error.ends_with(UNAUTHORIZED) {
                    self.report_connection(&project.host, error)?;
                }
                Ok(None)
            }
        }
    }

    /// The variables that sign the tools of the forges in for an agent, for the hosts of the
    /// projects it works on and no other.
    pub(super) fn forge_environment(&self, agent: &AgentRecord) -> Result<Vec<(&'static str, String)>> {
        let accounts = self.forge_accounts()?;
        if accounts.list().is_empty() {
            return Ok(Vec::new());
        }
        let remotes = self.remotes_of(agent);
        let variables = accounts.environment(&remotes).into_iter();
        Ok(variables.map(|(name, value)| (name, value.to_owned())).collect())
    }

    fn remotes(&self) -> MutexGuard<'_, HashMap<String, Option<String>>> {
        self.0.remotes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The addresses the projects of an agent are pushed to, as last read.
    pub(super) fn remotes_of(&self, agent: &AgentRecord) -> Vec<String> {
        let remotes = self.remotes();
        repos_of(agent)
            .filter_map(|path| remotes.get(path).cloned().flatten())
            .collect()
    }

    /// Reads where projects are pushed to. An agent needs it while nothing can wait for git: it is
    /// read before the agent exists, then again from time to time.
    pub(super) async fn read_remotes(&self, repo_paths: BTreeSet<String>) -> Result<()> {
        let read = blocking(move || {
            let remote = |path: String| {
                let url = foundry_git::remote_url(&path, "origin");
                (path, url)
            };
            repo_paths.into_iter().map(remote).collect::<Vec<_>>()
        })
        .await?;
        self.remotes().extend(read);
        Ok(())
    }

    /// Reads again where the projects of every agent are pushed to.
    pub async fn refresh_remotes(&self) -> Result<()> {
        let agents = self.store().list_agents(true)?;
        self.read_remotes(agents.iter().flat_map(repos_of).cloned().collect())
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::*;
    use crate::contract::{CreateAgentInput, RepoInput};
    use crate::testing::{Env, FakeServer, git};

    fn gitlab() -> FakeServer {
        FakeServer::start(|_| (200, json!({ "username": "jane" })))
    }

    fn input(server: &FakeServer, token: &str) -> ForgeAccountInput {
        ForgeAccountInput {
            address: server.address.clone(),
            token: token.to_owned(),
        }
    }

    #[tokio::test]
    async fn signs_the_tools_of_an_agent_in_on_the_host_of_its_project_only() {
        let env = Env::inheriting(&[("GITLAB_TOKEN", "inherited")]);
        let (company, other) = (gitlab(), gitlab());
        env.service
            .connect_forge(input(&other, "other"))
            .await
            .expect("connect");
        env.launch_default().await;
        assert_eq!(env.terminals.last().env("GITLAB_TOKEN"), Some("inherited"));

        env.service
            .connect_forge(input(&company, "company"))
            .await
            .expect("connect");
        let remote = format!("{}/team/shop.git", company.address);
        git(Path::new(&env.repo_path()), &["remote", "add", "origin", &remote]);
        env.launch(CreateAgentInput {
            ticket_ref: "PROJ-225".to_owned(),
            ..env.launch_input()
        })
        .await;
        let session = env.terminals.last();
        let given: Vec<_> = session
            .request
            .env
            .iter()
            .filter(|(name, _)| name == "GITLAB_TOKEN")
            .collect();
        assert_eq!(given.len(), 1);
        assert_eq!(given[0].1, "company");
        assert_eq!(session.env("GITLAB_HOST"), company.address.strip_prefix("http://"));
    }

    #[tokio::test]
    async fn tells_once_of_a_token_turned_down_until_the_forge_is_connected_again() {
        let env = Env::new();
        let server = gitlab();
        env.service
            .connect_forge(input(&server, "secret"))
            .await
            .expect("connect");
        let remote = format!("{}/team/shop.git", server.address);
        git(Path::new(&env.repo_path()), &["remote", "add", "origin", &remote]);
        let shop = RepoInput {
            name: "shop".to_owned(),
            path: env.repo_path(),
            ..RepoInput::default()
        };
        env.service.projects().add(shop).await.expect("project");
        env.forge.fail_with(Some(format!("refused {UNAUTHORIZED}")));
        let before = env.messages().len();
        for _ in 0..2 {
            env.service.poll_project_merge_requests().await.expect("poll");
        }
        assert_eq!(env.messages().len(), before + 1);
        let views = env.service.forge_views().expect("views");
        assert_eq!(
            (views.len(), views[0].account.as_str(), views[0].problem.is_some()),
            (1, "jane", true)
        );

        env.service
            .connect_forge(input(&server, "renewed"))
            .await
            .expect("connect");
        let views = env.service.forge_views().expect("views");
        assert_eq!((views.len(), &views[0].problem), (1, &None));
        env.service.disconnect_forge(&views[0].host).expect("disconnect");
        assert!(env.service.forge_views().expect("views").is_empty());
    }
}
