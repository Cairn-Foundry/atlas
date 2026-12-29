// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The jobs of the pipeline of a commit, one by one, for the master who watches them.

use serde_json::{Value, json};

use crate::contract::{Forge, JobState, JobView};

use super::{Api, MergeRequestRef, PAGE_SIZE, gitlab, text_at};

const READ: &str = "query($owner: String!, $name: String!, $sha: GitObjectID!) {
  repository(owner: $owner, name: $name) {
    object(oid: $sha) { ... on Commit { statusCheckRollup { contexts(first: 100) { nodes {
      __typename
      ... on CheckRun {
        name status conclusion detailsUrl startedAt completedAt
        checkSuite { workflowRun { workflow { name } } }
      }
      ... on StatusContext { context state targetUrl }
    } } } } }
  }
}";

pub(super) async fn read(api: &Api, merge_request: &MergeRequestRef, head_sha: &str) -> Result<Vec<JobView>, String> {
    match merge_request.forge {
        Forge::Github => {
            let (owner, name) = merge_request.project.split_once('/').unwrap_or_default();
            let variables = json!({ "owner": owner, "name": name, "sha": head_sha });
            Ok(parse_github(&api.graphql(READ, variables).await?))
        }
        Forge::Gitlab => {
            let project = gitlab::project_path(&merge_request.project);
            let details = api
                .get(&format!("{project}/merge_requests/{}", merge_request.number))
                .await?;
            let pipeline = &details["head_pipeline"];
            // As for its state: a pipeline of an earlier commit says nothing of this one.
            let Some(id) = pipeline["id"].as_u64().filter(|_| pipeline["sha"] == head_sha) else {
                return Ok(Vec::new());
            };
            // The pipeline of a fork may run in its own project.
            let project = pipeline["project_id"]
                .as_u64()
                .map_or(project, |id| format!("projects/{id}"));
            let jobs = api
                .get(&format!("{project}/pipelines/{id}/jobs?per_page={PAGE_SIZE}"))
                .await?;
            Ok(parse_gitlab(&jobs))
        }
    }
}

fn parse_github(answer: &Value) -> Vec<JobView> {
    let checks = answer.pointer("/data/repository/object/statusCheckRollup/contexts/nodes");
    let jobs = checks.and_then(Value::as_array).into_iter().flatten();
    jobs.map(|check| {
        if check["__typename"] == "StatusContext" {
            return JobView {
                name: text_at(check, "/context").unwrap_or_default(),
                stage: None,
                state: match check["state"].as_str().unwrap_or_default() {
                    "PENDING" | "EXPECTED" => JobState::Running,
                    "FAILURE" | "ERROR" => JobState::Failed,
                    _ => JobState::Success,
                },
                is_optional: false,
                url: text_at(check, "/targetUrl"),
                started_at: None,
                ended_at: None,
            };
        }
        let state = match (check["status"].as_str(), check["conclusion"].as_str()) {
            (Some("COMPLETED"), conclusion) => match conclusion.unwrap_or_default() {
                "FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE" | "ACTION_REQUIRED" => JobState::Failed,
                "CANCELLED" => JobState::Canceled,
                "SKIPPED" => JobState::Skipped,
                _ => JobState::Success,
            },
            (Some("IN_PROGRESS"), _) => JobState::Running,
            _ => JobState::Pending,
        };
        JobView {
            name: text_at(check, "/name").unwrap_or_default(),
            stage: text_at(check, "/checkSuite/workflowRun/workflow/name"),
            state,
            is_optional: false,
            url: text_at(check, "/detailsUrl"),
            started_at: text_at(check, "/startedAt"),
            ended_at: text_at(check, "/completedAt"),
        }
    })
    .collect()
}

fn parse_gitlab(answer: &Value) -> Vec<JobView> {
    let mut jobs: Vec<&Value> = answer.as_array().into_iter().flatten().collect();
    // The API gives the last created first, the reverse of the order they run in.
    jobs.sort_by_key(|job| job["id"].as_u64());
    jobs.into_iter()
        .map(|job| JobView {
            name: text_at(job, "/name").unwrap_or_default(),
            stage: text_at(job, "/stage"),
            state: match job["status"].as_str().unwrap_or_default() {
                "success" => JobState::Success,
                "failed" => JobState::Failed,
                "running" | "canceling" => JobState::Running,
                "canceled" => JobState::Canceled,
                "skipped" | "manual" => JobState::Skipped,
                _ => JobState::Pending,
            },
            is_optional: job["allow_failure"] == true,
            url: text_at(job, "/web_url"),
            started_at: text_at(job, "/started_at"),
            ended_at: text_at(job, "/finished_at"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states(jobs: &[JobView]) -> Vec<(&str, JobState)> {
        jobs.iter().map(|job| (job.name.as_str(), job.state)).collect()
    }

    #[test]
    fn reads_the_jobs_of_a_pull_request() {
        let jobs = parse_github(
            &json!({ "data": { "repository": { "object": { "statusCheckRollup": { "contexts": { "nodes": [
                { "__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "FAILURE",
                  "detailsUrl": "https://ci/1", "startedAt": "2026-01-01T10:00:00Z", "completedAt": "2026-01-01T10:01:00Z",
                  "checkSuite": { "workflowRun": { "workflow": { "name": "CI" } } } },
                { "__typename": "CheckRun", "name": "test", "status": "IN_PROGRESS", "conclusion": null },
                { "__typename": "CheckRun", "name": "deploy", "status": "QUEUED", "conclusion": null },
                { "__typename": "StatusContext", "context": "bot", "state": "SUCCESS", "targetUrl": null }
            ] } } } } } }),
        );
        assert_eq!(
            states(&jobs),
            [
                ("lint", JobState::Failed),
                ("test", JobState::Running),
                ("deploy", JobState::Pending),
                ("bot", JobState::Success)
            ]
        );
        assert_eq!(jobs[0].stage.as_deref(), Some("CI"));
        // A commit without any check.
        assert!(
            parse_github(&json!({ "data": { "repository": { "object": { "statusCheckRollup": null } } } })).is_empty()
        );
    }

    #[test]
    fn reads_the_jobs_of_a_merge_request_in_the_order_they_run() {
        let jobs = parse_gitlab(&json!([
            { "id": 3, "name": "deploy", "stage": "deploy", "status": "manual" },
            { "id": 2, "name": "audit", "stage": "test", "status": "failed", "allow_failure": true },
            { "id": 1, "name": "build", "stage": "build", "status": "created" }
        ]));
        assert_eq!(
            states(&jobs),
            [
                ("build", JobState::Pending),
                ("audit", JobState::Failed),
                ("deploy", JobState::Skipped)
            ]
        );
        assert!(jobs[1].is_optional);
    }
}
