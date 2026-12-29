// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The environment a forge deployed for a commit, when the pipeline of the project makes one.

use serde_json::Value;

use crate::contract::Forge;

use super::{Api, MergeRequestRef, PAGE_SIZE, gitlab, text_at};

/// A commit is seldom deployed to more places than that.
const DEPLOYMENTS_READ: usize = 5;

pub(super) async fn deployed(
    api: &Api,
    merge_request: &MergeRequestRef,
    head_sha: &str,
) -> Result<Option<String>, String> {
    match merge_request.forge {
        Forge::Github => {
            let deployments = format!("repos/{}/deployments", merge_request.project);
            let answer = api
                .get(&format!("{deployments}?sha={head_sha}&per_page={DEPLOYMENTS_READ}"))
                .await?;
            for deployment in answer.as_array().into_iter().flatten() {
                let Some(id) = deployment["id"].as_u64() else { continue };
                let statuses = api.get(&format!("{deployments}/{id}/statuses?per_page=1")).await?;
                if let Some(url) = github_url(&statuses) {
                    return Ok(Some(url));
                }
            }
            Ok(None)
        }
        Forge::Gitlab => {
            // The API filters by neither commit nor branch: the latest ones are read.
            let path = format!(
                "{}/deployments?status=success&order_by=id&sort=desc&per_page={PAGE_SIZE}",
                gitlab::project_path(&merge_request.project)
            );
            Ok(gitlab_url(&api.get(&path).await?, head_sha))
        }
    }
}

fn page_at(value: &Value, pointer: &str) -> Option<String> {
    text_at(value, pointer).filter(|url| url.starts_with("https://") || url.starts_with("http://"))
}

/// The page of a deployment by its latest status, which says when it is no longer there.
fn github_url(statuses: &Value) -> Option<String> {
    let latest = statuses.get(0)?;
    (latest["state"] == "success")
        .then(|| page_at(latest, "/environment_url"))
        .flatten()
}

fn gitlab_url(deployments: &Value, head_sha: &str) -> Option<String> {
    let deployments = deployments.as_array()?.iter();
    deployments
        .filter(|deployment| deployment["sha"] == head_sha)
        .find_map(|deployment| page_at(deployment, "/environment/external_url"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn finds_the_page_deployed_for_the_commit_and_no_other() {
        let page = "https://preview.example.com";
        let status = |state: &str, url: &str| json!([{ "state": state, "environment_url": url }]);
        assert_eq!(github_url(&status("success", page)).as_deref(), Some(page));
        assert_eq!(github_url(&status("inactive", page)), None);
        assert_eq!(github_url(&status("success", "")), None);
        assert_eq!(github_url(&json!([])), None);

        let deployments = json!([
            { "sha": "other", "environment": { "external_url": "https://other.example.com" } },
            { "sha": "abc", "environment": { "external_url": null } },
            { "sha": "abc", "environment": { "external_url": page } },
        ]);
        assert_eq!(gitlab_url(&deployments, "abc").as_deref(), Some(page));
        assert_eq!(gitlab_url(&deployments, "def"), None);
    }
}
