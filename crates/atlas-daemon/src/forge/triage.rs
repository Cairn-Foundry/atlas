// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Who a merge request is given to and how it is labelled, as the master sets them from Atlas.

use serde_json::{Value, json};

use crate::contract::{Forge, LabelView, PersonView, TriageField, TriageView};
use crate::language::tr;

use super::{Api, MergeRequestRef, PAGE_SIZE, github, gitlab, text_at};

/// Where each forge keeps what makes the triage of a merge request.
struct Shape {
    login: &'static str,
    author: &'static str,
    reviewers: &'static str,
}

fn shape(forge: Forge) -> Shape {
    match forge {
        Forge::Github => Shape {
            login: "login",
            author: "/user/login",
            reviewers: "requested_reviewers",
        },
        Forge::Gitlab => Shape {
            login: "username",
            author: "/author/username",
            reviewers: "reviewers",
        },
    }
}

/// The paths of the merge request, of the people of its project and of its labels.
fn paths(merge_request: &MergeRequestRef) -> [String; 3] {
    let (request, project, people) = match merge_request.forge {
        Forge::Github => (
            github::pull_path(merge_request),
            github::repository_path(merge_request),
            "assignees",
        ),
        Forge::Gitlab => (
            gitlab::merge_request_path(merge_request),
            gitlab::project_path(&merge_request.project),
            "members/all",
        ),
    };
    [
        request,
        format!("{project}/{people}?per_page={PAGE_SIZE}"),
        format!("{project}/labels?per_page={PAGE_SIZE}"),
    ]
}

pub(super) async fn read(api: &Api, merge_request: &MergeRequestRef) -> Result<TriageView, String> {
    let [request, people, labels] = paths(merge_request);
    let (request, people, labels) = tokio::try_join!(api.get(&request), api.get(&people), api.get(&labels))?;
    parse(merge_request.forge, &request, &people, &labels).ok_or_else(|| api.unexpected_answer())
}

fn people_of(list: &Value, login: &str) -> Option<Vec<PersonView>> {
    list.as_array()?
        .iter()
        // An account GitLab blocked is still a member: it can be given nothing.
        .filter(|person| person["state"].as_str().is_none_or(|state| state == "active"))
        .map(|person| {
            Some(PersonView {
                login: person[login].as_str()?.to_owned(),
                name: text_at(person, "/name").filter(|name| !name.is_empty()),
            })
        })
        .collect()
}

fn parse(forge: Forge, request: &Value, people: &Value, labels: &Value) -> Option<TriageView> {
    let shape = shape(forge);
    let named = |role: &str| -> Option<Vec<String>> {
        let people = people_of(&request[role], shape.login)?;
        Some(people.into_iter().map(|person| person.login).collect())
    };
    let labels = labels.as_array()?.iter().map(|label| {
        Some(LabelView {
            name: label["name"].as_str()?.to_owned(),
            // GitHub leaves the sharp sign out.
            color: label["color"].as_str()?.trim_start_matches('#').to_owned(),
        })
    });
    // An object on GitHub, its name alone on GitLab.
    let chosen = request["labels"].as_array()?.iter().map(|label| {
        let name = label.as_str().or_else(|| label["name"].as_str())?;
        Some(name.to_owned())
    });
    Some(TriageView {
        author: text_at(request, shape.author)?,
        people: people_of(people, shape.login)?,
        labels: labels.collect::<Option<_>>()?,
        assignees: named("assignees")?,
        reviewers: named(shape.reviewers)?,
        chosen_labels: chosen.collect::<Option<_>>()?,
    })
}

/// Gives a field of the merge request these names, and only them.
pub(super) async fn set(
    api: &Api,
    merge_request: &MergeRequestRef,
    field: TriageField,
    names: &[String],
) -> Result<(), String> {
    match merge_request.forge {
        Forge::Github => set_on_github(api, merge_request, field, names).await,
        Forge::Gitlab => set_on_gitlab(api, merge_request, field, names).await,
    }
}

async fn set_on_github(api: &Api, pull: &MergeRequestRef, field: TriageField, names: &[String]) -> Result<(), String> {
    // A pull request is an issue as well, and keeps its assignees and its labels there.
    let issue = format!("{}/issues/{}", github::repository_path(pull), pull.number);
    let body = match field {
        TriageField::Assignees => json!({ "assignees": names }),
        TriageField::Labels => json!({ "labels": names }),
        TriageField::Reviewers => return set_github_reviewers(api, pull, names).await,
    };
    api.call("PATCH", &issue, Some(body)).await.map(drop)
}

/// GitHub adds and removes reviewers, and knows no way to set them all.
async fn set_github_reviewers(api: &Api, pull: &MergeRequestRef, names: &[String]) -> Result<(), String> {
    let path = github::pull_path(pull);
    let asked = people_of(&api.get(&path).await?["requested_reviewers"], "login");
    let asked: Vec<String> = asked
        .ok_or_else(|| api.unexpected_answer())?
        .into_iter()
        .map(|person| person.login)
        .collect();
    let added: Vec<&String> = names.iter().filter(|name| !asked.contains(name)).collect();
    let removed: Vec<&String> = asked.iter().filter(|name| !names.contains(name)).collect();
    let path = format!("{path}/requested_reviewers");
    for (method, people) in [("POST", added), ("DELETE", removed)] {
        if !people.is_empty() {
            api.call(method, &path, Some(json!({ "reviewers": people }))).await?;
        }
    }
    Ok(())
}

async fn set_on_gitlab(
    api: &Api,
    merge_request: &MergeRequestRef,
    field: TriageField,
    names: &[String],
) -> Result<(), String> {
    let [path, people, _] = paths(merge_request);
    let body = match field {
        TriageField::Labels => json!({ "labels": names.join(",") }),
        TriageField::Assignees | TriageField::Reviewers => {
            let (request, members) = tokio::try_join!(api.get(&path), api.get(&people))?;
            // Someone already named may have left the project since.
            let known = [&members, &request["assignees"], &request["reviewers"]];
            let id_of = |name: &String| {
                let mut people = known.iter().filter_map(|list| list.as_array()).flatten();
                people
                    .find(|person| person["username"] == name.as_str())
                    .and_then(|person| person["id"].as_u64())
                    .ok_or_else(|| {
                        tr!(
                            "compte inconnu du projet : {name}",
                            "account unknown to the project: {name}"
                        )
                    })
            };
            let mut ids = names.iter().map(id_of).collect::<Result<Vec<_>, _>>()?;
            if ids.is_empty() {
                // How GitLab is told that nobody is left.
                ids.push(0);
            }
            let key = if field == TriageField::Assignees {
                "assignee_ids"
            } else {
                "reviewer_ids"
            };
            json!({ key: ids })
        }
    };
    api.call("PUT", &path, Some(body)).await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::super::tests::connected;
    use super::super::{ForgeClient as _, parse_merge_request_url};
    use super::*;
    use crate::testing::FakeServer;

    fn gitlab_server() -> FakeServer {
        FakeServer::start(|request| {
            let path = request.path.split('?').next().unwrap_or_default();
            let answer = match path {
                "/api/v4/user" => json!({ "username": "jane" }),
                "/api/v4/projects/team%2Fshop/members/all" => json!([
                    { "id": 3, "username": "jane", "name": "Jane Doe", "state": "active" },
                    { "id": 4, "username": "john", "name": "John Doe", "state": "active" },
                    { "id": 5, "username": "gone", "name": "Gone", "state": "blocked" },
                ]),
                "/api/v4/projects/team%2Fshop/labels" => json!([{ "name": "bug", "color": "#d9534f" }]),
                _ => json!({
                    "author": { "username": "jane" },
                    "assignees": [{ "id": 3, "username": "jane", "name": "Jane Doe", "state": "active" }],
                    "reviewers": [],
                    "labels": ["bug"],
                }),
            };
            (200, answer)
        })
    }

    #[tokio::test]
    async fn reads_who_can_be_named_and_who_is_on_gitlab() {
        let server = gitlab_server();
        let home = tempfile::tempdir().expect("home");
        let url = format!("{}/team/shop/-/merge_requests/7", server.address);
        let merge_request = parse_merge_request_url(&url).expect("link");
        let triage = connected(&server, home.path())
            .triage(merge_request)
            .await
            .expect("triage");
        let logins: Vec<_> = triage.people.iter().map(|person| person.login.as_str()).collect();
        assert_eq!(logins, ["jane", "john"]);
        assert_eq!(triage.labels[0].color, "d9534f");
        assert_eq!(
            (triage.assignees, triage.reviewers, triage.chosen_labels),
            (vec!["jane".to_owned()], Vec::new(), vec!["bug".to_owned()])
        );
    }

    #[tokio::test]
    async fn names_people_by_their_id_on_gitlab_and_nobody_by_zero() {
        let server = gitlab_server();
        let home = tempfile::tempdir().expect("home");
        let forge = connected(&server, home.path());
        let url = format!("{}/team/shop/-/merge_requests/7", server.address);
        let merge_request = parse_merge_request_url(&url).expect("link");
        let cases = [
            (TriageField::Reviewers, vec!["john"], json!({ "reviewer_ids": [4] })),
            (TriageField::Assignees, Vec::new(), json!({ "assignee_ids": [0] })),
            (TriageField::Labels, Vec::new(), json!({ "labels": "" })),
        ];
        for (field, names, expected) in cases {
            let names = names.into_iter().map(str::to_owned).collect();
            forge
                .set_triage(merge_request.clone(), field, names)
                .await
                .expect("set");
            let sent = server.requests().pop().expect("request");
            assert_eq!((sent.method.as_str(), sent.body), ("PUT", expected));
        }
        let unknown = forge.set_triage(merge_request, TriageField::Reviewers, vec!["ghost".to_owned()]);
        assert!(unknown.await.expect_err("unknown").contains("ghost"));
    }

    #[test]
    fn reads_the_labels_and_the_reviewers_of_github() {
        let request = json!({
            "user": { "login": "jane" },
            "assignees": [],
            "requested_reviewers": [{ "login": "john" }],
            "labels": [{ "name": "bug", "color": "d73a4a" }],
        });
        let people = json!([{ "login": "jane" }, { "login": "john" }]);
        let labels = json!([{ "name": "bug", "color": "d73a4a" }, { "name": "docs", "color": "0075ca" }]);
        let triage = parse(Forge::Github, &request, &people, &labels).expect("triage");
        assert_eq!(triage.author, "jane");
        assert_eq!(triage.reviewers, ["john"]);
        assert_eq!(triage.chosen_labels, ["bug"]);
        assert_eq!(triage.labels.len(), 2);
    }
}
