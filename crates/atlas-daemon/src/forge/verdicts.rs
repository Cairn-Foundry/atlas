// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the master says of the merge request of someone else, posted on its forge as one review:
//! a text, remarks on lines, and whether he asks for changes.

use serde_json::{Value, json};

use super::{Api, MergeRequestRef, github, gitlab, text_at};
use crate::contract::Verdict;
use crate::language::tr;

/// A remark on a line the merge request adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineRemark {
    pub path: String,
    pub previous_path: Option<String>,
    pub line: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeVerdict {
    pub verdict: Verdict,
    /// Never empty: a forge takes no review without a word.
    pub text: String,
    pub remarks: Vec<LineRemark>,
}

/// One review, posted whole or not at all.
pub async fn post_on_github(
    api: &Api,
    pull: &MergeRequestRef,
    head_sha: &str,
    verdict: &ForgeVerdict,
) -> Result<(), String> {
    let remarks = verdict
        .remarks
        .iter()
        .map(|remark| json!({ "path": remark.path, "line": remark.line, "side": "RIGHT", "body": remark.text }));
    let review = json!({
        "commit_id": head_sha,
        "event": match verdict.verdict {
            Verdict::Comment => "COMMENT",
            Verdict::RequestChanges => "REQUEST_CHANGES",
        },
        "body": verdict.text,
        "comments": remarks.collect::<Vec<_>>(),
    });
    let path = format!("{}/reviews", github::pull_path(pull));
    api.call("POST", &path, Some(review)).await.map(drop)
}

/// Drafts nobody else sees, published together: one that fails takes the others back.
pub async fn post_on_gitlab(
    api: &Api,
    merge_request: &MergeRequestRef,
    head_sha: &str,
    verdict: &ForgeVerdict,
) -> Result<(), String> {
    let path = gitlab::merge_request_path(merge_request);
    let details = api.get(&path).await?;
    let sha = |name: &str| text_at(&details, &format!("/diff_refs/{name}"));
    let (Some(base), Some(start), Some(head)) = (sha("base_sha"), sha("start_sha"), sha("head_sha")) else {
        return Err(api.unexpected_answer());
    };
    if head != head_sha {
        return Err(tr!("elle vient de changer", "it has just changed"));
    }
    let mut notes = vec![json!({ "note": verdict.text })];
    notes.extend(verdict.remarks.iter().map(|remark| {
        json!({
            "note": remark.text,
            "position": {
                "position_type": "text",
                "base_sha": base,
                "start_sha": start,
                "head_sha": head,
                "old_path": remark.previous_path.as_ref().unwrap_or(&remark.path),
                "new_path": remark.path,
                "new_line": remark.line,
            },
        })
    }));
    let drafts = format!("{path}/draft_notes");
    let mut ids = Vec::new();
    let outcome = publish(api, &drafts, notes, verdict.verdict, &mut ids).await;
    if outcome.is_err() {
        for id in &ids {
            // Best effort: the failure to tell is the one above.
            let _ = api.call("DELETE", &format!("{drafts}/{id}"), None).await;
        }
    }
    outcome
}

async fn publish(
    api: &Api,
    drafts: &str,
    notes: Vec<Value>,
    verdict: Verdict,
    ids: &mut Vec<Value>,
) -> Result<(), String> {
    for note in notes {
        let draft = api.call("POST", drafts, Some(note)).await?;
        gitlab::id_at(&draft, "/id").ok_or_else(|| api.unexpected_answer())?;
        ids.push(draft["id"].clone());
    }
    let state = match verdict {
        Verdict::Comment => "reviewed",
        Verdict::RequestChanges => "requested_changes",
    };
    // Named one by one: the drafts the master left on GitLab himself stay his.
    let request = json!({ "ids": ids, "reviewer_state": state });
    api.call("POST", &format!("{drafts}/bulk_publish"), Some(request))
        .await
        .map(drop)
}
