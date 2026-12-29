// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Jira through its API: the account of the master and the issues assigned to it, Jira Cloud and
//! Jira Data Center alike.

use std::path::{Path, PathBuf};

use atlas_link::routes::encoded;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::claude::write_secret;
use crate::contract::JiraInput;
use crate::error::{Error, Result, refuse};
use crate::forge::ForgeIssue;
use crate::http::{call, clean_token, safe_address};
use crate::language::tr;

const FILE: &str = "jira.json";
const PAGE_SIZE: u32 = 50;
const ASSIGNED: &str = "assignee = currentUser() AND statusCategory != Done ORDER BY updated DESC";

/// Where the connection is kept, its token included.
pub fn connection_path(home: &Path) -> PathBuf {
    home.join(FILE)
}

/// What opens the Jira of the master.
#[derive(Clone, Serialize, Deserialize)]
pub struct JiraConnection {
    pub site: String,
    email: String,
    token: String,
    /// Name of the account, as Jira gave it when it was connected.
    pub account: String,
}

/// An issue and its key, whose prefix names a project.
#[derive(Debug, PartialEq, Eq)]
pub struct JiraIssue {
    pub key: String,
    pub issue: ForgeIssue,
}

/// The root of the site, whatever page of it was pasted.
fn clean_site(site: &str) -> Result<String> {
    let Some(site) = safe_address(site) else {
        refuse!(
            "adresse de Jira : une adresse https, comme https://exemple.atlassian.net",
            "address of Jira: an https address, like https://example.atlassian.net"
        );
    };
    // A Data Center may live under a path of its own: only the pages of Jira are cut.
    let root = ["/browse/", "/jira/", "/projects/", "/secure/", "/issues/"]
        .iter()
        .filter_map(|page| site.find(page))
        .min()
        .unwrap_or(site.len());
    Ok(site[..root].to_owned())
}

fn failed(site: &str, reason: impl std::fmt::Display) -> Error {
    Error::refusal(tr!(
        "Jira ({site}) ne répond pas : {reason}",
        "Jira ({site}) does not answer: {reason}"
    ))
}

/// The words of a description: a plain text, or the document newer versions of the API give.
fn words(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().map(words).collect(),
        Value::Object(node) => {
            let text = node.get("text").map(words).unwrap_or_default();
            let content = node.get("content").map(words).unwrap_or_default();
            let is_block = node.get("type").and_then(Value::as_str) != Some("text");
            let end = if is_block { "\n" } else { "" };
            format!("{text}{content}{end}")
        }
        _ => String::new(),
    }
}

impl JiraConnection {
    /// Checks what the master gave by asking Jira whose account it is. Blocks.
    pub fn open(input: &JiraInput) -> Result<Self> {
        let mut connection = Self {
            site: clean_site(&input.site)?,
            email: input.email.trim().to_owned(),
            token: clean_token(&input.token)?,
            account: String::new(),
        };
        let me = connection.get("/rest/api/2/myself")?;
        let name = ["displayName", "emailAddress", "name"]
            .iter()
            .find_map(|field| me[*field].as_str().filter(|name| !name.is_empty()));
        let Some(name) = name else {
            return Err(failed(
                &connection.site,
                tr!(
                    "cette adresse n'est pas celle d'un Jira",
                    "this address is not one of a Jira"
                ),
            ));
        };
        connection.account = name.to_owned();
        Ok(connection)
    }

    pub fn read(home: &Path) -> Result<Option<Self>> {
        match std::fs::read(connection_path(home)) {
            Ok(content) => Ok(Some(serde_json::from_slice(&content)?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        Ok(write_secret(&connection_path(home), &serde_json::to_string(self)?)?)
    }

    pub fn forget(home: &Path) -> Result<()> {
        match std::fs::remove_file(connection_path(home)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Only Jira Cloud pairs its tokens with the address of an account.
    fn is_cloud(&self) -> bool {
        !self.email.is_empty()
    }

    fn authorization(&self) -> String {
        if self.is_cloud() {
            let pair = BASE64_STANDARD.encode(format!("{}:{}", self.email, self.token));
            format!("Basic {pair}")
        } else {
            format!("Bearer {}", self.token)
        }
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.call("GET", path, None)
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let url = format!("{}{path}", self.site);
        // A page to sign in is where a wrong address leads: no redirection is followed.
        let answer = call(method, &url, &self.authorization(), body, 0).map_err(|error| failed(&self.site, error))?;
        match answer.status {
            200 => {}
            204 => return Ok(Value::Null),
            401 | 403 => refuse!(
                "Jira ({}) refuse ce compte : vérifiez l'adresse e-mail et le jeton, qui a pu expirer",
                "Jira ({}) turns this account down: check the email address and the token, which may have expired",
                self.site
            ),
            status => return Err(failed(&self.site, format!("HTTP {status}"))),
        }
        serde_json::from_str(&answer.body)
            .map_err(|_| failed(&self.site, tr!("réponse illisible", "its answer cannot be read")))
    }

    /// The open issues assigned to the master, the latest changed first. Blocks.
    pub fn assigned(&self) -> Result<Vec<JiraIssue>> {
        let path = if self.is_cloud() {
            "/rest/api/2/search/jql"
        } else {
            "/rest/api/2/search"
        };
        let query = format!(
            "jql={}&fields=summary,description&maxResults={PAGE_SIZE}",
            encoded(ASSIGNED)
        );
        let answer = self.get(&format!("{path}?{query}"))?;
        let Some(issues) = answer["issues"].as_array() else {
            return Err(failed(
                &self.site,
                tr!("réponse illisible", "its answer cannot be read"),
            ));
        };
        Ok(issues.iter().filter_map(|issue| self.issue(issue)).collect())
    }

    fn issue(&self, issue: &Value) -> Option<JiraIssue> {
        let key = issue["key"].as_str()?;
        Some(JiraIssue {
            key: key.to_owned(),
            issue: ForgeIssue {
                title: issue["fields"]["summary"].as_str()?.to_owned(),
                body: words(&issue["fields"]["description"]),
                url: format!("{}/browse/{key}", self.site),
                label: format!("Jira, {key}"),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testing::FakeJira;

    fn input(site: &str, email: &str) -> JiraInput {
        JiraInput {
            site: site.to_owned(),
            email: email.to_owned(),
            token: "secret".to_owned(),
        }
    }

    #[test]
    fn sends_its_token_over_https_only_and_to_the_root_of_the_site() {
        for (given, kept) in [
            ("example.atlassian.net", "https://example.atlassian.net"),
            (
                "https://example.atlassian.net/browse/SHOP-1",
                "https://example.atlassian.net",
            ),
            ("https://example.com/tracker/", "https://example.com/tracker"),
            ("http://127.0.0.1:8080", "http://127.0.0.1:8080"),
        ] {
            assert_eq!(clean_site(given).expect(given), kept);
        }
        for refused in [
            "http://example.com",
            "",
            "ftp://example.com",
            "https://jane:pw@example.com",
        ] {
            assert!(clean_site(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn reads_the_assigned_issues_of_both_kinds_of_jira() {
        let document = json!({ "type": "doc", "content": [
            { "type": "paragraph", "content": [{ "type": "text", "text": "Le total " }, { "type": "text", "text": "est faux." }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Depuis hier." }] },
        ] });
        for (email, authorization, path, description, body) in [
            (
                "jane@example.com",
                "Basic amFuZUBleGFtcGxlLmNvbTpzZWNyZXQ=",
                "/rest/api/2/search/jql?",
                document,
                "Le total est faux.\nDepuis hier.",
            ),
            (
                "",
                "Bearer secret",
                "/rest/api/2/search?",
                json!("Le total est faux."),
                "Le total est faux.",
            ),
        ] {
            let jira = FakeJira::start(&[
                json!({ "key": "SHOP-12", "fields": { "summary": "Total du panier", "description": description } }),
            ]);
            let connection = JiraConnection::open(&input(&jira.site, email)).expect("connection");
            assert_eq!(connection.account, "Jane Doe");
            let issues = connection.assigned().expect("issues");
            assert_eq!(issues.len(), 1);
            assert_eq!(issues[0].key, "SHOP-12");
            assert_eq!(issues[0].issue.body.trim(), body);
            assert_eq!(issues[0].issue.url, format!("{}/browse/SHOP-12", jira.site));
            let asked = jira.requests();
            assert!(asked.iter().all(|(_, given)| given == authorization), "{asked:?}");
            assert!(asked[1].0.starts_with(path), "{asked:?}");
        }
    }

    #[test]
    fn says_why_jira_could_not_be_read() {
        let jira = FakeJira::start(&[]);
        let connection = JiraConnection::open(&input(&jira.site, "jane@example.com")).expect("connection");
        jira.answer_with(401);
        assert!(
            connection
                .assigned()
                .unwrap_err()
                .to_string()
                .contains("refuse ce compte")
        );
        // Where a site sends whoever is not signed in: the token must not follow.
        jira.answer_with(302);
        assert!(connection.assigned().unwrap_err().to_string().contains("HTTP 302"));
        assert_eq!(jira.requests().len(), 3);
    }

    #[test]
    fn keeps_the_token_out_of_the_reach_of_the_other_accounts_of_the_machine() {
        let home = tempfile::tempdir().expect("home");
        assert!(JiraConnection::read(home.path()).expect("none").is_none());
        let jira = FakeJira::start(&[]);
        let connection = JiraConnection::open(&input(&jira.site, "jane@example.com")).expect("connection");
        connection.save(home.path()).expect("save");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(connection_path(home.path()))
                .expect("file")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let read = JiraConnection::read(home.path()).expect("read").expect("connection");
        assert_eq!(read.authorization(), connection.authorization());
        JiraConnection::forget(home.path()).expect("forget");
        assert!(JiraConnection::read(home.path()).expect("none").is_none());
    }
}
