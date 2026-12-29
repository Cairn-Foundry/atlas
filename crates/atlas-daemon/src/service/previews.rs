// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the master tries a delivery: the environment its forge deployed, else the application of
//! the project, started from the folder of the agent.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{MutexGuard, PoisonError};

use crate::contract::{DeliveryRef, EnvironmentAddress, EnvironmentView};
use crate::error::{Result, refuse};
use crate::preview::{Preview, Start, wait_until_ready};
use crate::store::{AgentRecord, MergeRequestRecord};

use super::{AgentService, Event};

const LOG: &str = "preview.log";

impl AgentService {
    fn previews(&self) -> MutexGuard<'_, HashMap<String, Preview>> {
        self.0.previews.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn is_environment_open(&self, agent_id: &str) -> bool {
        self.previews().contains_key(agent_id)
    }

    /// The command that runs the application the agent works on, and the folder to run it from.
    fn preview_command(&self, agent: &AgentRecord) -> Result<Option<(String, String)>> {
        let others = agent.workspaces.iter();
        let folders = std::iter::once((&agent.repo_path, &agent.worktree_path))
            .chain(others.map(|workspace| (&workspace.repo_path, &workspace.worktree_path)));
        let repos = self.projects().list()?;
        for (repo_path, folder) in folders {
            let repo = repos.iter().find(|repo| repo.path == *repo_path);
            if let Some(command) = repo.and_then(|repo| repo.preview.clone())
                && Path::new(folder).is_dir()
            {
                return Ok(Some((command, folder.clone())));
            }
        }
        Ok(None)
    }

    /// Where a delivery can be tried, none when nothing says how.
    pub(super) async fn environment_of(
        &self,
        agent: &AgentRecord,
        merge_request: &MergeRequestRecord,
        delivery: &DeliveryRef,
    ) -> Result<Option<EnvironmentView>> {
        let reference = crate::forge::parse_merge_request_url(&delivery.url);
        if let Some((reference, head)) = reference.zip(merge_request.head_sha.clone()) {
            match self.0.deps.forge.environment(reference, head).await {
                Ok(Some(url)) => return Ok(Some(EnvironmentView::Online { url })),
                Ok(None) => {}
                // Not every token may read the deployments: the changes still show.
                Err(error) => tracing::info!("{}: {error}", delivery.url),
            }
        }
        // The code of someone else does not run here for a click.
        let content = self.store().delivery(&agent.id, &delivery.url)?;
        let is_local = content.assignment.is_none() && self.preview_command(agent)?.is_some();
        Ok(is_local.then_some(EnvironmentView::Local))
    }

    /// Starts the application from the folder of the agent, or finds it running, and says where it
    /// answers.
    pub async fn open_environment(&self, delivery: &DeliveryRef) -> Result<EnvironmentAddress> {
        let (agent, _, _) = self.require_delivery(delivery)?;
        if self.store().delivery(&agent.id, &delivery.url)?.assignment.is_some() {
            refuse!(
                "cette MR vous est attribuée : Atlas ne lance pas le code de quelqu'un d'autre",
                "this MR is assigned to you: Atlas does not run the code of someone else"
            );
        }
        let log_path = self.agent_dir(&agent.id)?.join(LOG);
        let running = self.previews().get(&agent.id).map(|preview| preview.port);
        let port = match running {
            Some(port) => port,
            None => {
                let Some((command, folder)) = self.preview_command(&agent)? else {
                    refuse!(
                        "aucune commande ne lance ce projet : dites-la à la session principale",
                        "no command runs this project: tell it to the main session"
                    );
                };
                let (preview, mut child) = Preview::start(&command, &folder, &log_path)?;
                let port = preview.port;
                self.previews().insert(agent.id.clone(), preview);
                let (service, agent_id) = (self.clone(), agent.id.clone());
                tokio::spawn(async move {
                    let _ = child.wait().await;
                    // Another one may have taken its place since.
                    let ended = {
                        let mut previews = service.previews();
                        let is_same = previews.get(&agent_id).is_some_and(|preview| preview.port == port);
                        is_same.then(|| previews.remove(&agent_id)).flatten()
                    };
                    if let Some(preview) = ended {
                        preview.forget();
                        service.emit(Event::Deliveries);
                    }
                });
                port
            }
        };
        let is_running = || {
            self.previews()
                .get(&agent.id)
                .is_some_and(|preview| preview.port == port)
        };
        match wait_until_ready(port, &log_path, is_running).await {
            Start::Ready => {
                self.emit(Event::Deliveries);
                Ok(EnvironmentAddress {
                    url: format!("http://localhost:{port}"),
                })
            }
            Start::Ended(log) => refuse!("l'environnement s'est arrêté : {log}", "the environment stopped: {log}"),
            Start::Silent => {
                self.close_environment(&agent.id);
                refuse!(
                    "l'environnement ne répond pas sur le port {port}, que sa commande doit prendre dans PORT ou {{port}} : voir {}",
                    "the environment does not answer on the port {port}, which its command must take from PORT or {{port}}: see {}",
                    log_path.display()
                );
            }
        }
    }

    /// Stops the application of an agent, with all it started.
    pub fn close_environment(&self, agent_id: &str) {
        let closed = self.previews().remove(agent_id);
        if closed.is_some() {
            drop(closed);
            self.emit(Event::Deliveries);
        }
    }

    pub(super) fn close_environments(&self) {
        self.previews().clear();
    }

    /// Stops the applications of the agents that have nothing left to try: merged, closed or archived.
    pub fn close_idle_environments(&self) -> Result<()> {
        if self.previews().is_empty() {
            return Ok(());
        }
        let tried: Vec<String> = self.delivery_views()?.into_iter().map(|view| view.agent_id).collect();
        let idle: Vec<String> = self
            .previews()
            .keys()
            .filter(|agent_id| !tried.contains(agent_id))
            .cloned()
            .collect();
        for agent_id in idle {
            self.close_environment(&agent_id);
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::contract::RepoInput;
    use crate::service::deliveries::tests::{delivered, small};
    use crate::testing::{Env, MR, reading, refusal};

    async fn delivery_running(env: &Env, command: &str) -> DeliveryRef {
        let shop = RepoInput {
            name: "shop".to_owned(),
            path: env.repo_path(),
            ..RepoInput::default()
        };
        env.service.projects().add(shop).await.expect("project");
        let delivery = delivered(env, small()).await;
        assert_eq!(
            env.service
                .delivery_detail(&delivery)
                .await
                .expect("detail")
                .environment,
            None
        );
        env.service
            .projects()
            .set_preview("shop", Some(command))
            .expect("command");
        delivery
    }

    #[tokio::test]
    async fn runs_the_application_from_the_folder_of_the_agent_until_the_merge() {
        let env = Env::new();
        let server = "python3 -m http.server {port} --bind 127.0.0.1";
        let delivery = delivery_running(&env, server).await;
        let detail = env.service.delivery_detail(&delivery).await.expect("detail");
        assert_eq!(detail.environment, Some(EnvironmentView::Local));
        let opened = env.service.open_environment(&delivery).await.expect("open");
        let again = env.service.open_environment(&delivery).await.expect("again");
        assert_eq!(opened, again, "one application for one agent");
        assert!(env.service.delivery_views().expect("views")[0].is_environment_open);

        env.service.merge_deliveries(&[delivery]).await.expect("merge");
        env.service.close_idle_environments().expect("close");
        let port: u16 = opened
            .url
            .rsplit(':')
            .next()
            .and_then(|port| port.parse().ok())
            .expect("port");
        // The system ends a killed process a moment after the signal.
        let closed = async {
            while tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), closed)
            .await
            .expect("the application stopped");
    }

    #[tokio::test]
    async fn says_why_an_application_did_not_start() {
        let env = Env::new();
        let delivery = delivery_running(&env, "echo 'no such script'; exit 1").await;
        let refused = refusal(env.service.open_environment(&delivery).await);
        assert!(refused.contains("no such script"), "{refused}");
        assert!(!env.service.is_environment_open(&delivery.agent_id));
    }

    #[tokio::test]
    async fn prefers_the_environment_the_forge_deployed() {
        let env = Env::new();
        let delivery = delivery_running(&env, "true").await;
        env.forge
            .set_environment(Some("https://preview.example.com".to_owned()));
        env.forge.set(MR, Ok(reading()));
        let detail = env.service.delivery_detail(&delivery).await.expect("detail");
        let url = "https://preview.example.com".to_owned();
        assert_eq!(detail.environment, Some(EnvironmentView::Online { url }));
    }
}
