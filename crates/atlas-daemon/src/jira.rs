// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Jira through its API: the account of the master and the issues assigned to it, Jira Cloud and
//! Jira Data Center alike.

use std::path::{Path, PathBuf};

use atlas_link::routes::encoded;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::claude::write_secret;
use crate::contract::JiraInput;
use crate::error::{Error, Result, refuse};
use crate::forge::ForgeIssue;
use crate::http::{Answer, call, clean_token, safe_address};
use crate::language::tr;
use crate::ticket::{Category, Stage, Status, may_move, pick};

const FILE: &str = "jira.json";
const PAGE_SIZE: u32 = 50;
const ASSIGNED: &str = "assignee = currentUser() AND statusCategory != Done ORDER BY updated DESC";

/// Where the connections are kept, their tokens included.
pub fn connection_path(home: &Path) -> PathBuf {
    home.join(FILE)
}

/// What opens one Jira of the master.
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
        self.read_answer(&self.send(method, path, body)?)
    }

    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Answer> {
        let url = format!("{}{path}", self.site);
        // A page to sign in is where a wrong address leads: no redirection is followed.
        call(method, &url, &self.authorization(), body, 0).map_err(|error| failed(&self.site, error))
    }

    fn read_answer(&self, answer: &Answer) -> Result<Value> {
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

    /// The key of the issue a link of this Jira points to.
    pub fn key_of<'a>(&self, url: &'a str) -> Option<&'a str> {
        let key = url.strip_prefix(self.site.as_str())?.strip_prefix("/browse/")?;
        let key = key.split(['?', '#']).next()?;
        is_key(key).then_some(key)
    }

    /// The link of the issue a ticket reference names, none when it is not written as a key.
    pub fn link_of(&self, reference: &str) -> Option<String> {
        is_key(reference).then(|| format!("{}/browse/{reference}", self.site))
    }

    /// Moves an issue to a stage through a transition its workflow offers, never backwards; returns
    /// the name of its new status, none when it stays where it is. `last` is the status Atlas gave
    /// it before. Blocks.
    pub fn advance(&self, key: &str, stage: Stage, last: Option<&str>) -> Result<Option<String>> {
        let answer = self.send("GET", &format!("/rest/api/2/issue/{key}?fields=status"), None)?;
        // A reference written as a key need not be one of this Jira.
        if answer.status == 404 {
            return Ok(None);
        }
        let current = status(&self.read_answer(&answer)?["fields"]["status"]);
        if !current.is_some_and(|current| may_move(&current, stage, last)) {
            return Ok(None);
        }
        let path = format!("/rest/api/2/issue/{key}/transitions");
        let answer = self.get(&path)?;
        let transitions = answer["transitions"].as_array().map(Vec::as_slice).unwrap_or_default();
        let mut offered: Vec<Status> = Vec::new();
        for reached in transitions.iter().filter_map(|transition| status(&transition["to"])) {
            // Two ways to one status are one choice.
            if !offered.contains(&reached) {
                offered.push(reached);
            }
        }
        let Some(wanted) = pick(stage, &offered) else {
            return Ok(None);
        };
        let transition = transitions
            .iter()
            .find(|transition| status(&transition["to"]).as_ref() == Some(wanted));
        let request = json!({ "transition": { "id": transition.map(|transition| &transition["id"]) } });
        self.call("POST", &path, Some(&request))?;
        Ok(Some(wanted.name.clone()))
    }
}

/// The connections, one for each site.
#[derive(Clone, Default)]
pub struct JiraConnections(Vec<JiraConnection>);

/// What the file holds: a list, or the only connection an earlier version could keep.
#[derive(Deserialize)]
#[serde(untagged)]
enum Kept {
    Several(Vec<JiraConnection>),
    One(JiraConnection),
}

impl JiraConnections {
    pub fn read(home: &Path) -> Result<Self> {
        match std::fs::read(connection_path(home)) {
            Ok(content) => Ok(Self(match serde_json::from_slice(&content)? {
                Kept::Several(connections) => connections,
                Kept::One(connection) => vec![connection],
            })),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn save(&self, home: &Path) -> Result<()> {
        Ok(write_secret(&connection_path(home), &serde_json::to_string(&self.0)?)?)
    }

    pub fn list(&self) -> &[JiraConnection] {
        &self.0
    }

    /// Keeps a connection in place of the one its site had.
    pub fn keep(&mut self, connection: JiraConnection, home: &Path) -> Result<()> {
        self.0.retain(|known| known.site != connection.site);
        self.0.push(connection);
        self.save(home)
    }

    pub fn forget(&mut self, site: &str, home: &Path) -> Result<()> {
        self.0.retain(|known| known.site != site);
        self.save(home)
    }

    /// The connection of the site a link leads to, and the key of the issue.
    pub fn issue_of(&self, url: &str) -> Option<(JiraConnection, String)> {
        self.0
            .iter()
            .find_map(|connection| Some((connection.clone(), connection.key_of(url)?.to_owned())))
    }
}

/// `SHOP-12`: the only shape that goes in the path of a request.
fn is_key(reference: &str) -> bool {
    reference.split_once('-').is_some_and(|(prefix, number)| {
        prefix.starts_with(|first: char| first.is_ascii_uppercase())
            && prefix
                .chars()
                .all(|character| character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_')
            && number.parse::<u64>().is_ok_and(|number| number > 0)
            && number.chars().all(|character| character.is_ascii_digit())
    })
}

fn status(value: &Value) -> Option<Status> {
    Some(Status {
        id: value["id"].as_str()?.to_owned(),
        name: value["name"].as_str()?.to_owned(),
        category: match value["statusCategory"]["key"].as_str() {
            Some("new") => Some(Category::New),
            Some("indeterminate") => Some(Category::Started),
            Some("done") => Some(Category::Done),
            _ => None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeJira, FakeServer};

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
    fn moves_an_issue_through_a_transition_its_workflow_offers() {
        let to = |id: &str, name: &str, category: &str| json!({ "id": id, "name": name, "statusCategory": { "key": category } });
        let current = to("1", "To Do", "new");
        let transitions = json!([
            { "id": "11", "to": to("2", "En cours", "indeterminate") },
            { "id": "12", "to": to("2", "En cours", "indeterminate") },
            { "id": "13", "to": to("3", "Livré", "done") },
        ]);
        let server = FakeServer::start(move |request| {
            let path = request.path.split('?').next().unwrap_or_default();
            match (request.method.as_str(), path) {
                (_, "/rest/api/2/myself") => (200, json!({ "displayName": "Jane Doe" })),
                (_, "/rest/api/2/issue/SHOP-12") => (200, json!({ "fields": { "status": current } })),
                ("GET", "/rest/api/2/issue/SHOP-12/transitions") => (200, json!({ "transitions": transitions })),
                ("POST", "/rest/api/2/issue/SHOP-12/transitions") => (204, Value::Null),
                _ => (404, Value::Null),
            }
        });
        let connection = JiraConnection::open(&input(&server.address, "jane@example.com")).expect("connection");
        let link = connection.link_of("SHOP-12").expect("link");
        assert_eq!(connection.key_of(&link), Some("SHOP-12"));
        for other in ["relancesParMail", "SHOP-12/../13", "shop-12", "SHOP-", "SHOP-+1"] {
            assert_eq!(connection.link_of(other), None, "{other}");
        }
        let advance = |key, stage| connection.advance(key, stage, None).expect("advance");
        assert_eq!(advance("SHOP-12", Stage::InProgress).as_deref(), Some("En cours"));
        let asked = server.requests().pop().expect("request");
        assert_eq!(asked.body, json!({ "transition": { "id": "11" } }));
        let count = server.requests().len();
        assert_eq!(
            advance("SHOP-12", Stage::InReview),
            None,
            "no status stands for a review"
        );
        assert_eq!(advance("INFRA-1", Stage::InProgress), None);
        assert!(server.requests()[count..].iter().all(|request| request.method == "GET"));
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
        let mut connections = JiraConnections::read(home.path()).expect("none");
        assert!(connections.list().is_empty());
        let jira = FakeJira::start(&[]);
        let connection = JiraConnection::open(&input(&jira.site, "jane@example.com")).expect("connection");
        connections.keep(connection.clone(), home.path()).expect("save");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(connection_path(home.path()))
                .expect("file")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let mut read = JiraConnections::read(home.path()).expect("read");
        assert_eq!(read.list().len(), 1);
        assert_eq!(read.list()[0].authorization(), connection.authorization());
        read.forget(&connection.site, home.path()).expect("forget");
        assert!(JiraConnections::read(home.path()).expect("none").list().is_empty());
    }

    #[test]
    fn keeps_one_connection_for_each_site_next_to_the_one_of_an_earlier_version() {
        let connection = |site: &str, token: &str| JiraConnection {
            site: site.to_owned(),
            email: String::new(),
            token: token.to_owned(),
            account: "Jane Doe".to_owned(),
        };
        let home = tempfile::tempdir().expect("home");
        let earlier = serde_json::to_string(&connection("https://one.example.com", "old")).expect("json");
        std::fs::write(connection_path(home.path()), earlier).expect("file");
        let mut connections = JiraConnections::read(home.path()).expect("read");
        for (site, token) in [("https://two.example.com", "two"), ("https://one.example.com", "new")] {
            connections.keep(connection(site, token), home.path()).expect("keep");
        }
        let connections = JiraConnections::read(home.path()).expect("read");
        assert_eq!(connections.list().len(), 2);
        let (found, key) = connections
            .issue_of("https://one.example.com/browse/SHOP-12")
            .expect("issue");
        assert_eq!((found.token.as_str(), key.as_str()), ("new", "SHOP-12"));
        assert!(
            connections
                .issue_of("https://three.example.com/browse/SHOP-12")
                .is_none()
        );
    }
}
