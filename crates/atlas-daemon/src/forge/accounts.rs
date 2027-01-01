// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The forges the user connected with a token, one account for each host: github.com, gitlab.com
//! and a self-hosted instance live side by side.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{ForgeProject, login_pointer, split_remote, text_at};
use crate::claude::write_secret;
use crate::contract::{Forge, ForgeAccountInput};
use crate::error::{Error, Result, refuse};
use crate::http::{Answer, call, clean_token, safe_address};
use crate::language::tr;

const FILE: &str = "forges.json";
const GITHUB: &str = "github.com";
/// The hosts GitHub keeps for the companies that choose where their data lives.
const GITHUB_RESIDENCY: &str = ".ghe.com";
/// A project that was renamed answers with its new address.
const REDIRECTS: u32 = 3;

/// Where the accounts are kept, their tokens included.
pub fn accounts_path(home: &Path) -> PathBuf {
    home.join(FILE)
}

/// What opens one forge.
#[derive(Clone, Serialize, Deserialize)]
pub struct ForgeAccount {
    pub forge: Forge,
    /// Scheme and host, the port included when it is not the usual one.
    address: String,
    token: String,
    /// Name of the account, as the forge gave it when it was connected.
    pub account: String,
}

/// The kinds of forge a host may be, the likeliest first: its name says it, or the forge itself.
fn kinds_of(host: &str) -> &'static [Forge] {
    if host == GITHUB || host.ends_with(GITHUB_RESIDENCY) {
        &[Forge::Github]
    } else if host == "gitlab.com" {
        &[Forge::Gitlab]
    } else if host.contains("github") {
        &[Forge::Github, Forge::Gitlab]
    } else {
        &[Forge::Gitlab, Forge::Github]
    }
}

fn without_port(host: &str) -> &str {
    host.split(':').next().unwrap_or(host)
}

impl ForgeAccount {
    /// Checks what the user gave by asking the forge whose token it is, whatever page of it was
    /// pasted. Blocks.
    pub fn open(input: &ForgeAccountInput) -> Result<Self> {
        let Some(address) = safe_address(&input.address) else {
            refuse!(
                "adresse de la forge : une adresse https, comme https://gitlab.example.com",
                "address of the forge: an https address, like https://gitlab.example.com"
            );
        };
        let start = address.find("://").map_or(0, |at| at + 3);
        let end = address[start..].find('/').map_or(address.len(), |at| start + at);
        let address = address[..end].to_lowercase();
        let token = clean_token(&input.token)?;
        let mut refusal = None;
        for forge in kinds_of(&address[start..]) {
            let mut account = Self {
                forge: *forge,
                address: address.clone(),
                token: token.clone(),
                account: String::new(),
            };
            match account.call("GET", "user", None) {
                Ok(user) => {
                    if let Some(name) = text_at(&user, login_pointer(*forge)) {
                        account.account = name;
                        return Ok(account);
                    }
                }
                // A token turned down says which forge it is; the rest may come from the wrong guess.
                Err(error) if refusal.is_none() || error.ends_with(UNAUTHORIZED) => refusal = Some(error),
                Err(_) => {}
            }
        }
        Err(Error::refusal(refusal.unwrap_or_else(|| {
            tr!(
                "{address} n'est ni un GitHub ni un GitLab",
                "{address} is neither a GitHub nor a GitLab"
            )
        })))
    }

    pub fn host(&self) -> &str {
        self.address.split_once("://").map_or(&self.address, |(_, host)| host)
    }

    fn url(&self, path: &str) -> String {
        let (address, host) = (&self.address, self.host());
        let is_graphql = path == "graphql";
        match self.forge {
            Forge::Github if host == GITHUB || host.ends_with(GITHUB_RESIDENCY) => format!("https://api.{host}/{path}"),
            Forge::Github if !is_graphql => format!("{address}/api/v3/{path}"),
            Forge::Gitlab if !is_graphql => format!("{address}/api/v4/{path}"),
            _ => format!("{address}/api/graphql"),
        }
    }

    /// Asks the API, or says why it could not be, the status of the answer in its words. Blocks.
    pub fn call(&self, method: &str, path: &str, body: Option<&Value>) -> std::result::Result<Value, String> {
        let host = self.host();
        let authorization = format!("Bearer {}", self.token);
        let Answer { status, body } = call(method, &self.url(path), &authorization, body, REDIRECTS)
            .map_err(|error| tr!("{host} ne répond pas : {error}", "{host} does not answer: {error}"))?;
        let answer: Option<Value> = if body.is_empty() {
            Some(Value::Null)
        } else {
            serde_json::from_str(&body).ok()
        };
        match (status, answer) {
            (200..300, Some(answer)) => Ok(answer),
            (401, _) => Err(tr!(
                "{host} refuse le jeton, qui a pu expirer {UNAUTHORIZED}",
                "{host} turns the token down, which may have expired {UNAUTHORIZED}"
            )),
            (200..300, None) => Err(tr!("réponse inattendue de {host}", "unexpected answer from {host}")),
            (status, answer) => {
                let detail = answer.and_then(|answer| match answer.get("message").or(answer.get("error"))? {
                    Value::String(message) => Some(message.clone()),
                    message => Some(message.to_string()),
                });
                let detail = detail.unwrap_or_default();
                Err(tr!(
                    "{host} a refusé : {detail} (HTTP {status})",
                    "{host} refused: {detail} (HTTP {status})"
                ))
            }
        }
    }

    /// What gives `gh` or `glab` this account in the session of an agent.
    fn variables(&self) -> [(&'static str, &str); 2] {
        let host = self.host();
        match self.forge {
            Forge::Github if host == GITHUB || host.ends_with(GITHUB_RESIDENCY) => {
                [("GH_TOKEN", &self.token), ("GH_HOST", host)]
            }
            Forge::Github => [("GH_ENTERPRISE_TOKEN", &self.token), ("GH_HOST", host)],
            Forge::Gitlab => [("GITLAB_TOKEN", &self.token), ("GITLAB_HOST", host)],
        }
    }
}

/// How the refusal of a token ends, whatever the language.
pub const UNAUTHORIZED: &str = "(HTTP 401)";

#[derive(Clone, Default)]
pub struct ForgeAccounts(Vec<ForgeAccount>);

impl ForgeAccounts {
    pub fn read(home: &Path) -> Result<Self> {
        match std::fs::read(accounts_path(home)) {
            Ok(content) => Ok(Self(serde_json::from_slice(&content)?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn save(&self, home: &Path) -> Result<()> {
        Ok(write_secret(&accounts_path(home), &serde_json::to_string(&self.0)?)?)
    }

    pub fn list(&self) -> &[ForgeAccount] {
        &self.0
    }

    /// The account of a host. A remote may name it with another port, the one of SSH or of a proxy.
    pub fn of(&self, host: &str) -> Option<&ForgeAccount> {
        let exact = self.0.iter().find(|account| account.host().eq_ignore_ascii_case(host));
        exact.or_else(|| {
            let is_same =
                |account: &&ForgeAccount| without_port(account.host()).eq_ignore_ascii_case(without_port(host));
            self.0.iter().find(is_same)
        })
    }

    /// Keeps an account in place of the one its host had.
    pub fn keep(&mut self, account: ForgeAccount, home: &Path) -> Result<()> {
        self.0.retain(|known| known.host() != account.host());
        self.0.push(account);
        self.save(home)
    }

    pub fn forget(&mut self, host: &str, home: &Path) -> Result<()> {
        self.0.retain(|known| known.host() != host);
        self.save(home)
    }

    /// The project a git remote points to. A connected host says which forge it is, another only by
    /// its name.
    pub fn project_of(&self, remote: &str) -> Option<ForgeProject> {
        let (host, path) = split_remote(remote)?;
        let (forge, host) = match self.of(host) {
            Some(account) => (account.forge, account.host()),
            None if host.contains("github") => (Forge::Github, host),
            None if host.contains("gitlab") => (Forge::Gitlab, host),
            None => return None,
        };
        Some(ForgeProject {
            forge,
            host: host.to_owned(),
            path: path.to_owned(),
        })
    }

    /// The variables that sign `gh` and `glab` in for these remotes, the first one winning: each tool
    /// takes a single host this way.
    pub fn environment<'a>(&'a self, remotes: &[String]) -> Vec<(&'static str, &'a str)> {
        let mut variables: Vec<(&'static str, &str)> = Vec::new();
        for (host, _) in remotes.iter().filter_map(|remote| split_remote(remote)) {
            let added = self.of(host).map(ForgeAccount::variables);
            if added.is_some_and(|added| variables.iter().all(|(name, _)| *name != added[1].0)) {
                variables.extend(added.into_iter().flatten());
            }
        }
        variables
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testing::FakeServer;

    fn account(forge: Forge, address: &str, token: &str) -> ForgeAccount {
        ForgeAccount {
            forge,
            address: address.to_owned(),
            token: token.to_owned(),
            account: "jane".to_owned(),
        }
    }

    fn input(address: &str) -> ForgeAccountInput {
        ForgeAccountInput {
            address: address.to_owned(),
            token: " secret\n".to_owned(),
        }
    }

    #[test]
    fn reaches_the_api_where_each_kind_of_forge_serves_it() {
        for (forge, address, rest, graphql) in [
            (
                Forge::Github,
                "https://github.com",
                "https://api.github.com/user",
                "https://api.github.com/graphql",
            ),
            (
                Forge::Github,
                "https://shop.ghe.com",
                "https://api.shop.ghe.com/user",
                "https://api.shop.ghe.com/graphql",
            ),
            (
                Forge::Github,
                "https://git.example.com",
                "https://git.example.com/api/v3/user",
                "https://git.example.com/api/graphql",
            ),
            (
                Forge::Gitlab,
                "https://git.example.com:8443",
                "https://git.example.com:8443/api/v4/user",
                "https://git.example.com:8443/api/graphql",
            ),
        ] {
            let account = account(forge, address, "secret");
            assert_eq!(account.url("user"), rest);
            assert_eq!(account.url("graphql"), graphql);
        }
    }

    #[test]
    fn finds_which_forge_a_host_is_by_asking_it() {
        for (path, field, forge) in [
            ("/api/v4/user", "username", Forge::Gitlab),
            ("/api/v3/user", "login", Forge::Github),
        ] {
            let server = FakeServer::start(move |request| {
                if request.path == path {
                    (200, json!({ field: "jane" }))
                } else {
                    (404, json!({ "message": "Not Found" }))
                }
            });
            let account = ForgeAccount::open(&input(&format!("{}/team/shop", server.address))).expect("account");
            assert_eq!((account.forge, account.account.as_str()), (forge, "jane"));
            assert_eq!(account.address, server.address);
            let asked = server.requests();
            assert!(asked.iter().all(|request| request.authorization == "Bearer secret"));
        }
    }

    #[test]
    fn says_why_a_forge_was_not_connected() {
        let server = FakeServer::start(|_| (401, json!({ "message": "401 Unauthorized" })));
        let refusal = ForgeAccount::open(&input(&server.address)).err().expect("refused");
        assert!(refusal.to_string().ends_with(UNAUTHORIZED), "{refusal}");
        assert!(ForgeAccount::open(&input("http://gitlab.example.com")).is_err());
        let empty = ForgeAccountInput {
            token: "  ".to_owned(),
            ..input("gitlab.com")
        };
        assert!(ForgeAccount::open(&empty).is_err());
    }

    #[test]
    fn keeps_two_instances_of_the_same_forge_apart() {
        let home = tempfile::tempdir().expect("home");
        let mut accounts = ForgeAccounts::read(home.path()).expect("none");
        for account in [
            account(Forge::Gitlab, "https://gitlab.com", "public"),
            account(Forge::Gitlab, "https://code.example.com", "old"),
            account(Forge::Gitlab, "https://code.example.com", "company"),
        ] {
            accounts.keep(account, home.path()).expect("save");
        }
        let mut accounts = ForgeAccounts::read(home.path()).expect("read");
        assert_eq!(accounts.list().len(), 2);
        let (public, company) = (
            "git@gitlab.com:team/shop.git".to_owned(),
            "ssh://git@code.example.com:2222/team/shop.git".to_owned(),
        );
        // Its name says nothing of a forge: the account does.
        let project = accounts.project_of(&company).expect("project");
        assert_eq!(
            (project.forge, project.host.as_str()),
            (Forge::Gitlab, "code.example.com")
        );
        assert_eq!(
            accounts.environment(&[company.clone(), public.clone()]),
            [("GITLAB_TOKEN", "company"), ("GITLAB_HOST", "code.example.com")]
        );
        assert_eq!(accounts.environment(&[public])[0], ("GITLAB_TOKEN", "public"));
        accounts.forget("code.example.com", home.path()).expect("forget");
        assert!(accounts.project_of(&company).is_none());
        assert!(accounts.environment(&[company]).is_empty());
    }
}
