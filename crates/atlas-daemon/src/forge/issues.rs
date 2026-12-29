// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Moving an issue on its forge: the status of GitLab or the column of a GitHub project when the
//! team uses one, else the labels it already has. Closing is what done means on both.

use atlas_link::routes::encoded;
use serde_json::{Value, json};

use crate::contract::Forge;
use crate::language::tr;
use crate::ticket::{Category, Stage, Status, is_status_label, may_move, pick, stage_of};

use super::{Api, ForgeProject, PAGE_SIZE, gitlab, link_segments, text_at};

/// An issue on its forge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueRef {
    pub project: ForgeProject,
    pub number: u64,
}

/// The issue a link points to, none when it is not one of a forge Atlas knows.
pub fn parse_issue_url(url: &str) -> Option<IssueRef> {
    let (host, segments) = link_segments(url)?;
    let (forge, path, number) = match segments.as_slice() {
        [path @ .., "-", "issues" | "work_items", number] if path.len() > 1 => (Forge::Gitlab, path, number),
        [path @ .., "issues", number] if path.len() == 2 => (Forge::Github, path, number),
        _ => return None,
    };
    Some(IssueRef {
        project: ForgeProject {
            forge,
            host: host.to_owned(),
            path: path.join("/"),
        },
        number: number.parse().ok().filter(|number| *number > 0)?,
    })
}

/// What became of the status an issue has besides its labels.
enum Board {
    /// The issue has none, or none that stands for the stage.
    Absent,
    /// It stands where it must stay.
    Kept,
    Moved(String),
}

/// Moves the issue to `stage` and returns the name of its new status, none when it stays where it
/// is. `last` is the status Atlas gave it before.
pub(super) async fn advance(
    api: &Api,
    issue: &IssueRef,
    stage: Stage,
    last: Option<&str>,
) -> Result<Option<String>, String> {
    let (path, project) = match issue.project.forge {
        Forge::Github => {
            let project = format!("repos/{}", issue.project.path);
            (format!("{project}/issues/{}", issue.number), project)
        }
        Forge::Gitlab => {
            let project = gitlab::project_path(&issue.project.path);
            (format!("{project}/issues/{}", issue.number), project)
        }
    };
    let details = api.get(&path).await?;
    let state = text_at(&details, "/state").ok_or_else(|| api.unexpected_answer())?;
    if state == "closed" {
        return Ok(None);
    }
    let board = match issue.project.forge {
        Forge::Github => github_board(api, issue, stage, last).await,
        Forge::Gitlab => gitlab_board(api, issue, &details, stage, last).await,
    };
    // An older version, a plan or a token without this right: the labels are still there.
    let board = board.unwrap_or_else(|error| {
        tracing::info!("{path}: {error}");
        Board::Absent
    });
    let labels = label_names(&details["labels"]);
    match board {
        Board::Kept => return Ok(None),
        Board::Moved(name) if stage != Stage::Done => return Ok(Some(name)),
        _ => {}
    }
    let (added, name) = if stage == Stage::Done {
        (None, tr!("fermé", "closed"))
    } else {
        let offered = label_names(&api.get(&format!("{project}/labels?per_page={PAGE_SIZE}")).await?);
        let Some(label) = label_to_give(&labels, &offered, stage, last) else {
            return Ok(None);
        };
        (Some(label.clone()), label)
    };
    let removed = labels
        .iter()
        .filter(|label| is_status_label(label) && Some(*label) != added.as_ref())
        .map(String::as_str)
        .collect();
    match issue.project.forge {
        Forge::Github => github_update(api, &path, added.as_deref(), removed).await?,
        Forge::Gitlab => gitlab_update(api, &path, added.as_deref(), removed).await?,
    }
    Ok(Some(name))
}

/// The names of the labels of an answer: a list of names on GitLab, of labels elsewhere.
fn label_names(labels: &Value) -> Vec<String> {
    let labels = labels.as_array().into_iter().flatten();
    labels
        .filter_map(|label| label.as_str().or_else(|| label["name"].as_str()))
        .map(str::to_owned)
        .collect()
}

fn label_to_give(labels: &[String], offered: &[String], stage: Stage, last: Option<&str>) -> Option<String> {
    let status = |name: &String| Status {
        id: name.clone(),
        name: name.clone(),
        category: None,
    };
    let furthest = labels.iter().max_by_key(|label| stage_of(label));
    let current = furthest.filter(|label| stage_of(label).is_some());
    let current = status(current.unwrap_or(&String::new()));
    if !may_move(&current, stage, last) {
        return None;
    }
    let offered: Vec<Status> = offered.iter().map(status).collect();
    pick(stage, &offered).map(|label| label.name.clone())
}

async fn github_update(api: &Api, path: &str, added: Option<&str>, removed: Vec<&str>) -> Result<(), String> {
    match added {
        Some(label) => {
            let request = json!({ "labels": [label] });
            api.call("POST", &format!("{path}/labels"), Some(request)).await?;
        }
        None => {
            let request = json!({ "state": "closed", "state_reason": "completed" });
            api.call("PATCH", path, Some(request)).await?;
        }
    }
    for label in removed {
        api.call("DELETE", &format!("{path}/labels/{}", encoded(label)), None)
            .await?;
    }
    Ok(())
}

async fn gitlab_update(api: &Api, path: &str, added: Option<&str>, removed: Vec<&str>) -> Result<(), String> {
    let mut request = json!({});
    match added {
        Some(label) => request["add_labels"] = json!(label),
        None => request["state_event"] = json!("close"),
    }
    if !removed.is_empty() {
        request["remove_labels"] = json!(removed.join(","));
    }
    api.call("PUT", path, Some(request)).await.map(drop)
}

const GITHUB_BOARD: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    issue(number: $number) {
      projectItems(first: 20, includeArchived: false) {
        nodes {
          id
          project { id closed field(name: \"Status\") { ... on ProjectV2SingleSelectField { id options { id name } } } }
          fieldValueByName(name: \"Status\") { ... on ProjectV2ItemFieldSingleSelectValue { name } }
        }
      }
    }
  }
}";
const GITHUB_MOVE: &str = "mutation($project: ID!, $item: ID!, $field: ID!, $option: String!) {
  updateProjectV2ItemFieldValue(input: { projectId: $project, itemId: $item, fieldId: $field, value: { singleSelectOptionId: $option } }) {
    projectV2Item { id }
  }
}";

/// Moves the issue in every open project it is in.
async fn github_board(api: &Api, issue: &IssueRef, stage: Stage, last: Option<&str>) -> Result<Board, String> {
    let (owner, name) = issue.project.path.split_once('/').unwrap_or_default();
    let variables = json!({ "owner": owner, "name": name, "number": issue.number });
    let answer = api.graphql(GITHUB_BOARD, variables).await?;
    let items = answer.pointer("/data/repository/issue/projectItems/nodes");
    let mut board = Board::Absent;
    let mut is_held = false;
    for item in items.and_then(Value::as_array).into_iter().flatten() {
        let project = &item["project"];
        let options: Vec<Status> = project["field"]["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(status)
            .collect();
        if project["closed"] == true || options.is_empty() {
            continue;
        }
        let current = Status {
            id: String::new(),
            name: text_at(item, "/fieldValueByName/name").unwrap_or_default(),
            category: None,
        };
        if !may_move(&current, stage, last) {
            // In the done column, the issue itself may still be open: it is left to close.
            is_held |= stage != Stage::Done || stage_of(&current.name) != Some(Stage::Done);
            continue;
        }
        let Some(option) = pick(stage, &options) else {
            continue;
        };
        let variables = json!({
            "project": project["id"], "item": item["id"], "field": project["field"]["id"], "option": option.id,
        });
        api.graphql(GITHUB_MOVE, variables).await?;
        board = Board::Moved(option.name.clone());
    }
    // One project where someone holds the issue is enough not to close it.
    if is_held && (stage == Stage::Done || matches!(board, Board::Absent)) {
        return Ok(Board::Kept);
    }
    Ok(board)
}

const GITLAB_BOARD: &str = "query($path: ID!, $iid: String!) {
  project(fullPath: $path) {
    issue(iid: $iid) { status { id name category } }
    workItemTypes(name: ISSUE) {
      nodes { widgetDefinitions { ... on WorkItemWidgetDefinitionStatus { allowedStatuses { id name category } } } }
    }
  }
}";
const GITLAB_MOVE: &str = "mutation($id: WorkItemID!, $status: WorkItemsStatusesStatusID!) {
  workItemUpdate(input: { id: $id, statusWidget: { status: $status } }) { errors }
}";

async fn gitlab_board(
    api: &Api,
    issue: &IssueRef,
    details: &Value,
    stage: Stage,
    last: Option<&str>,
) -> Result<Board, String> {
    let variables = json!({ "path": issue.project.path, "iid": issue.number.to_string() });
    let answer = api.graphql(GITLAB_BOARD, variables).await?;
    let Some(current) = answer.pointer("/data/project/issue/status").and_then(status) else {
        return Ok(Board::Absent);
    };
    if !may_move(&current, stage, last) {
        return Ok(Board::Kept);
    }
    // Closing gives the issue the status the team chose for it.
    if stage == Stage::Done {
        return Ok(Board::Absent);
    }
    let definitions = answer
        .pointer("/data/project/workItemTypes/nodes/0/widgetDefinitions")
        .and_then(Value::as_array);
    let offered: Vec<Status> = definitions
        .into_iter()
        .flatten()
        .filter_map(|definition| definition["allowedStatuses"].as_array())
        .flatten()
        .filter_map(status)
        .collect();
    let Some(wanted) = pick(stage, &offered) else {
        return Ok(Board::Absent);
    };
    let id = details["id"].as_u64().ok_or_else(|| api.unexpected_answer())?;
    let variables = json!({ "id": format!("gid://gitlab/WorkItem/{id}"), "status": wanted.id });
    let answer = api.graphql(GITLAB_MOVE, variables).await?;
    match text_at(&answer, "/data/workItemUpdate/errors/0") {
        Some(error) => Err(api.failed(&error)),
        None => Ok(Board::Moved(wanted.name.clone())),
    }
}

/// A status as GraphQL gives it, with its category on GitLab.
fn status(value: &Value) -> Option<Status> {
    Some(Status {
        id: text_at(value, "/id")?,
        name: text_at(value, "/name")?,
        category: match value["category"].as_str().unwrap_or_default().to_uppercase().as_str() {
            "TRIAGE" | "TO_DO" => Some(Category::New),
            "IN_PROGRESS" => Some(Category::Started),
            "DONE" | "CANCELED" => Some(Category::Done),
            _ => None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::ForgeClient;
    use crate::forge::tests::connected;
    use crate::testing::{FakeServer, HttpRequest};

    /// Answers as a forge with one issue, which GraphQL says `board` of.
    fn forge(user: &'static str, state: &'static str, labels: Value, board: Value) -> FakeServer {
        let offered = json!([{ "name": "bug" }, { "name": "status::doing" }, { "name": "status::review" }]);
        FakeServer::start(move |request| {
            let path = request.path.split('?').next().unwrap_or_default();
            let body = if path.ends_with("/user") {
                json!({ user: "jane" })
            } else if path.ends_with("/graphql") {
                json!({ "data": board })
            } else if path.ends_with("/labels") {
                offered.clone()
            } else {
                json!({ "id": 90, "state": state, "labels": labels })
            };
            (200, body)
        })
    }

    async fn advance_on(server: &FakeServer, link: &str, stage: Stage) -> (Option<String>, Vec<HttpRequest>) {
        let home = tempfile::tempdir().expect("home");
        let client = connected(server, home.path());
        let issue = parse_issue_url(&format!("{}/{link}", server.address)).expect("issue");
        let name = client.advance_issue(issue, stage, None).await.expect("moved");
        let writes = server.requests().into_iter().filter(|request| {
            let is_mutation = request.body["query"]
                .as_str()
                .is_some_and(|query| query.starts_with("mutation"));
            is_mutation || (request.method != "GET" && !request.path.ends_with("/graphql"))
        });
        (name, writes.collect())
    }

    #[test]
    fn reads_the_link_of_an_issue_and_of_nothing_else() {
        let read = |url| parse_issue_url(url).map(|issue| (issue.project.forge, issue.project.path, issue.number));
        let gitlab = Some((Forge::Gitlab, "team/web/shop".to_owned(), 12));
        assert_eq!(read("https://example.com/team/web/shop/-/issues/12#note_3"), gitlab);
        assert_eq!(read("https://example.com/team/web/shop/-/work_items/12"), gitlab);
        assert_eq!(
            read("https://github.com/team/shop/issues/12?a=b"),
            Some((Forge::Github, "team/shop".to_owned(), 12))
        );
        for other in [
            "https://github.com/team/shop/pull/12",
            "https://github.com/team/shop/issues",
            "https://example.com/team/shop/-/merge_requests/12",
            "https://example.atlassian.net/browse/SHOP-12",
        ] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[tokio::test]
    async fn gives_an_issue_of_gitlab_the_label_the_team_already_has() {
        let server = forge("username", "opened", json!(["bug", "status::doing"]), json!({}));
        let (name, writes) = advance_on(&server, "team/shop/-/issues/12", Stage::InReview).await;
        assert_eq!(name.as_deref(), Some("status::review"));
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].method, "PUT");
        assert_eq!(
            writes[0].body,
            json!({ "add_labels": "status::review", "remove_labels": "status::doing" })
        );

        let server = forge("username", "opened", json!(["status::review"]), json!({}));
        let (name, writes) = advance_on(&server, "team/shop/-/issues/12", Stage::InProgress).await;
        assert_eq!((name, writes.len()), (None, 0), "it never goes backwards");
    }

    #[tokio::test]
    async fn moves_the_status_of_gitlab_rather_than_a_label_and_leaves_one_it_does_not_know() {
        let board = |status: &str| {
            json!({ "project": {
                "issue": { "status": { "id": "s1", "name": status, "category": "in_progress" } },
                "workItemTypes": { "nodes": [{ "widgetDefinitions": [{}, { "allowedStatuses": [
                    { "id": "s1", "name": "In progress", "category": "in_progress" },
                    { "id": "s2", "name": "In review", "category": "in_progress" },
                ] }] }] },
            } })
        };
        let server = forge("username", "opened", json!([]), board("In progress"));
        let (name, writes) = advance_on(&server, "team/shop/-/issues/12", Stage::InReview).await;
        assert_eq!((name.as_deref(), writes.len()), (Some("In review"), 1));
        let variables = &writes[0].body["variables"];
        assert_eq!(*variables, json!({ "id": "gid://gitlab/WorkItem/90", "status": "s2" }));

        for stage in [Stage::InReview, Stage::Done] {
            let server = forge("username", "opened", json!([]), board("QA"));
            let (name, writes) = advance_on(&server, "team/shop/-/issues/12", stage).await;
            assert_eq!((name, writes.len()), (None, 0));
        }
    }

    #[tokio::test]
    async fn moves_an_issue_of_github_in_its_project_then_closes_it() {
        let board = json!({ "repository": { "issue": { "projectItems": { "nodes": [{
            "id": "item",
            "project": { "id": "project", "closed": false, "field": { "id": "field", "options": [
                { "id": "o1", "name": "Todo" }, { "id": "o2", "name": "In Progress" }, { "id": "o3", "name": "Done" },
            ] } },
            "fieldValueByName": { "name": "Todo" },
        }] } } } });
        let server = forge("login", "open", json!([{ "name": "status::doing" }]), board.clone());
        let (name, writes) = advance_on(&server, "team/shop/issues/12", Stage::InProgress).await;
        assert_eq!((name.as_deref(), writes.len()), (Some("In Progress"), 1));
        assert_eq!(writes[0].body["variables"]["option"], "o2");

        let server = forge("login", "open", json!([{ "name": "status::doing" }]), board.clone());
        let (_, writes) = advance_on(&server, "team/shop/issues/12", Stage::Done).await;
        let methods: Vec<&str> = writes.iter().map(|request| request.method.as_str()).collect();
        assert_eq!(methods, ["POST", "PATCH", "DELETE"]);
        assert_eq!(writes[1].body["state"], "closed");
        assert!(writes[2].path.ends_with("/issues/12/labels/status%3A%3Adoing"));

        let server = forge("login", "closed", json!([]), board);
        let (name, writes) = advance_on(&server, "team/shop/issues/12", Stage::Done).await;
        assert_eq!((name, writes.len()), (None, 0), "the merge already closed it");
    }
}
