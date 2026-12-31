// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The discussion of a merge request: a thread of its own, beside the page the master reads, that
//! answers his questions and hands what he asks for to the channel that carries the work.

use crate::contract::{DeliveryRef, MergeRequestState};
use crate::error::{Result, refuse};
use crate::forge::parse_merge_request_url;
use crate::store::{AgentRecord, ChannelRecord, MergeRequestRecord};

use super::AgentService;

/// Longer, the changes of a file would fill the session that reads them.
const PATCH_MAX_CHARS: usize = 60_000;

impl AgentService {
    /// The thread of the discussion of a delivery, opened the first time.
    pub fn discuss_delivery(&self, delivery: &DeliveryRef) -> Result<ChannelRecord> {
        let (agent, merge_request, _) = self.require_delivery(delivery)?;
        let title = merge_request.title.as_deref().unwrap_or(&agent.title);
        self.store().discussion_of(&merge_request.url, title, &agent.repo_path)
    }

    /// The merge request a discussion is about, with the agent that wrote it, else one that read it.
    fn discussed(&self, discussion: &ChannelRecord) -> Result<(AgentRecord, MergeRequestRecord)> {
        let reference = discussion.discusses.as_deref().and_then(parse_merge_request_url);
        let mut found = None;
        for agent in reference
            .as_ref()
            .map(|reference| self.followers(reference))
            .transpose()?
            .unwrap_or_default()
        {
            let is_author = !self.is_reviewing(&agent)?;
            if found.is_none() || is_author {
                found = Some(agent);
            }
            if is_author {
                break;
            }
        }
        let merge_request = found.as_ref().and_then(|agent| {
            let mut followed = agent.merge_requests.iter();
            followed.find(|followed| parse_merge_request_url(&followed.url) == reference)
        });
        match (merge_request.cloned(), found) {
            (Some(merge_request), Some(agent)) => Ok((agent, merge_request)),
            _ => refuse!("plus aucun agent ne suit cette MR", "no agent follows this MR any more"),
        }
    }

    /// The channel that carries the merge request of a discussion.
    pub fn channel_discussed(&self, discussion: &ChannelRecord) -> Result<String> {
        match self.discussed(discussion)?.0.channel {
            Some(channel) => Ok(channel.id),
            None => refuse!("cette MR n'a pas de channel", "this MR has no channel"),
        }
    }

    /// What the session of a discussion is told of where it stands, for its role.
    pub fn describe_discussion(&self, discussion: &ChannelRecord) -> Result<String> {
        let url = discussion.discusses.as_deref().unwrap_or_default();
        let folder = match self.discussed(discussion) {
            Ok((agent, _)) => format!("its folder: {}", agent.worktree_path),
            // Merged, and its agent gone: what was already said is still there to talk about.
            Err(_) => "its folder is gone".to_owned(),
        };
        Ok(format!("The merge request: \"{}\", {url}, {folder}.", discussion.title))
    }

    pub async fn describe_discussed(&self, discussion: &ChannelRecord) -> Result<String> {
        let (agent, merge_request) = self.discussed(discussion)?;
        let detail = self.delivery_detail(&delivery_ref(&agent, &merge_request)).await?;
        let state = match merge_request.state {
            Some(MergeRequestState::Merged) => "merged",
            Some(MergeRequestState::Closed) => "closed",
            Some(MergeRequestState::Draft) => "draft",
            _ => "open",
        };
        let mut lines = vec![
            format!("Title: {}", merge_request.title.as_deref().unwrap_or(&agent.title)),
            format!("Link: {}", merge_request.url),
            format!("State: {state}"),
            format!(
                "Target branch: {}",
                merge_request.target_branch.as_deref().unwrap_or("not read yet")
            ),
            format!("Folder of the work: {}", agent.worktree_path),
        ];
        lines.extend(
            merge_request
                .pipeline
                .map(|pipeline| format!("Pipeline: {}", pipeline.as_str())),
        );
        if merge_request.has_conflicts {
            lines.push("It conflicts with its target branch.".to_owned());
        }
        lines.extend(detail.risk_note.map(|note| format!("Risk: {note}")));
        lines.extend(
            detail
                .sections
                .iter()
                .map(|section| format!("\n{}:\n{}", section.title, section.text)),
        );
        for finding in detail.findings.iter().flatten() {
            let line = finding.line.map(|line| format!(":{line}")).unwrap_or_default();
            let place = finding.path.as_ref().map(|path| format!(" ({path}{line})"));
            lines.push(format!(
                "\nFound by the review: {}{}\n{}",
                finding.title,
                place.unwrap_or_default(),
                finding.text
            ));
        }
        lines.push("\nFiles:".to_owned());
        lines.extend(
            detail
                .files
                .iter()
                .map(|file| format!("{} +{} -{}", file.path, file.added, file.removed)),
        );
        Ok(lines.join("\n"))
    }

    pub async fn describe_change(&self, discussion: &ChannelRecord, path: &str) -> Result<String> {
        let (agent, merge_request) = self.discussed(discussion)?;
        let detail = self.delivery_detail(&delivery_ref(&agent, &merge_request)).await?;
        let Some(file) = detail.files.into_iter().find(|file| file.path == path) else {
            refuse!("cette MR ne change pas {path}", "this MR does not change {path}");
        };
        Ok(match file.patch {
            Some(patch) if patch.chars().count() > PATCH_MAX_CHARS => format!(
                "{}\n[cut here: read the file itself for the rest]",
                patch.chars().take(PATCH_MAX_CHARS).collect::<String>()
            ),
            Some(patch) => patch,
            None => "Binary, or too large to be shown: read the file itself.".to_owned(),
        })
    }
}

fn delivery_ref(agent: &AgentRecord, merge_request: &MergeRequestRecord) -> DeliveryRef {
    DeliveryRef {
        agent_id: agent.id.clone(),
        url: merge_request.url.clone(),
        head_sha: None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::deliveries::tests::{delivered, small};
    use crate::testing::{Env, refusal};

    #[tokio::test]
    async fn a_discussion_is_one_thread_apart_from_the_channels() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        let channels = env.service.channel_views(false).expect("channels").len();
        let discussion = env.service.discuss_delivery(&delivery).expect("discussion");
        let again = env.service.discuss_delivery(&delivery).expect("discussion");
        assert_eq!(discussion.id, again.id);
        assert_eq!(env.service.channel_views(false).expect("channels").len(), channels);
        assert!(!env.service.start_naming(&discussion.id).expect("naming"));
    }

    #[tokio::test]
    async fn reads_the_merge_request_and_one_of_its_files() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        let discussion = env.service.discuss_delivery(&delivery).expect("discussion");
        let read = env.service.describe_discussed(&discussion).await.expect("read");
        assert!(read.contains("src/export.rs +1 -1"), "{read}");
        let change = env.service.describe_change(&discussion, "src/export.rs").await;
        assert_eq!(change.expect("change"), "@@ -1 +1 @@\n-a\n+b");
        let unknown = env.service.describe_change(&discussion, "src/autre.rs").await;
        assert!(refusal(unknown).contains("ne change pas"));
    }

    #[tokio::test]
    async fn a_discussion_nobody_goes_on_with_is_forgotten() {
        let env = Env::new();
        let delivery = delivered(&env, small()).await;
        let discussion = env.service.discuss_delivery(&delivery).expect("discussion");
        env.clock.advance_minutes(6 * 24 * 60);
        env.service.sweep_channels().expect("sweep");
        assert!(env.store.get_channel(&discussion.id).expect("read").is_some());
        env.clock.advance_minutes(2 * 24 * 60);
        env.service.sweep_channels().expect("sweep");
        assert!(env.store.get_channel(&discussion.id).expect("read").is_none());
    }
}
