// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The routes of the daemon, named once for the side that serves them and the side that calls them.
//! `{name}` stands for a part [`path`] fills in.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, PercentEncode, utf8_percent_encode};

pub const HEALTH: &str = "/api/health";
pub const STATE: &str = "/api/state";
pub const TOOLS: &str = "/api/tools";
pub const JIRA: &str = "/api/jira";
pub const JIRA_SITE: &str = "/api/jira/{site}";
pub const FORGES: &str = "/api/forges";
pub const FORGE: &str = "/api/forges/{host}";
pub const USAGE: &str = "/api/usage";
pub const ARCHIVED_WORKFLOWS: &str = "/api/archived-workflows";
pub const DAEMON_STOP: &str = "/api/daemon/stop";
pub const LANGUAGE: &str = "/api/language";
pub const SETTINGS: &str = "/api/settings";
pub const ONBOARDING: &str = "/api/onboarding";
pub const NOTES: &str = "/api/notes";

pub const AGENTS: &str = "/api/agents";
pub const AGENT_SESSIONS: &str = "/api/agents/{id}/sessions";
pub const AGENT_RESUME: &str = "/api/agents/{id}/resume";
pub const AGENT_CLOSE: &str = "/api/agents/{id}/close";
pub const AGENT_SKIP_STEP: &str = "/api/agents/{id}/skip-step";
pub const AGENT_ARCHIVE: &str = "/api/agents/{id}/archive";
pub const AGENT_RESTORE: &str = "/api/agents/{id}/restore";
pub const AGENT_PLAN_DECISION: &str = "/api/agents/{id}/plan-decision";

pub const REPOS: &str = "/api/repos";
pub const REPO: &str = "/api/repos/{name}";
pub const REPO_NOTES: &str = "/api/repos/{name}/notes";
pub const FOUND_REPOS: &str = "/api/found-repos";

pub const BRICKS: &str = "/api/bricks";
pub const BRICK_ENABLED: &str = "/api/bricks/{id}/enabled";
pub const BRICK_CACHE_TTL: &str = "/api/bricks/{id}/cache-ttl";

pub const ORCHESTRATOR_RESET: &str = "/api/orchestrator/reset";
pub const ORCHESTRATOR_RUN_STOP: &str = "/api/orchestrator/runs/{id}/stop";

pub const MESSAGES: &str = "/api/messages";
pub const MESSAGE_CATALOGUE_CHANGE: &str = "/api/messages/{id}/catalogue-change";
pub const MESSAGE_WITHDRAW: &str = "/api/messages/{id}/withdraw";
pub const MESSAGE_UNDO: &str = "/api/messages/{id}/undo";

pub const MAIN_THREAD: &str = "/api/threads/main";
pub const CHANNELS: &str = "/api/channels";
pub const ARCHIVED_CHANNELS: &str = "/api/archived-channels";
pub const CHANNEL: &str = "/api/channels/{id}";
pub const CHANNEL_THREAD: &str = "/api/channels/{id}/thread";
pub const CHANNEL_TITLE: &str = "/api/channels/{id}/title";
pub const CHANNEL_ARCHIVE: &str = "/api/channels/{id}/archive";
pub const CHANNEL_REOPEN: &str = "/api/channels/{id}/reopen";
pub const CHANNEL_DELETION: &str = "/api/channels/{id}/deletion";

pub const CARD_ANSWER: &str = "/api/cards/{id}/answer";
pub const DECISION_CORRECT: &str = "/api/decisions/{id}/correct";
pub const LAUNCH_START: &str = "/api/launches/{id}/start";
pub const LAUNCH_CANCEL: &str = "/api/launches/{id}/cancel";

pub const TASKS: &str = "/api/tasks";
pub const TASK_COMMENTS: &str = "/api/tasks/{id}/comments";
pub const TASK_STATE: &str = "/api/tasks/{id}/state";

pub const DELIVERIES: &str = "/api/deliveries";
pub const DELIVERY_APPROVE: &str = "/api/deliveries/approve";
pub const DELIVERY_DISCUSSION: &str = "/api/deliveries/discussion";
pub const DELIVERY_OPTIONS: &str = "/api/deliveries/options";
pub const DELIVERY_FILE: &str = "/api/deliveries/file";
pub const DELIVERY_PICTURES: &str = "/api/deliveries/pictures";
pub const DELIVERY_PIPELINE: &str = "/api/deliveries/pipeline";
pub const DELIVERY_RESOLVE: &str = "/api/deliveries/resolve";
pub const DELIVERY_FEEDBACK: &str = "/api/deliveries/feedback";
pub const DELIVERY_FIX: &str = "/api/deliveries/fix";
pub const DELIVERY_REVIEW: &str = "/api/deliveries/review";
pub const DELIVERY_VERDICT: &str = "/api/deliveries/verdict";
pub const DELIVERY_TRIAGE: &str = "/api/deliveries/triage";
pub const DELIVERY_THREADS: &str = "/api/deliveries/threads";
pub const DELIVERY_AWAITING: &str = "/api/deliveries/awaiting";
pub const DELIVERIES_REFRESH: &str = "/api/deliveries/refresh";
pub const DELIVERY_ENVIRONMENT: &str = "/api/deliveries/environment";
pub const DELIVERY_ENVIRONMENT_STOP: &str = "/api/deliveries/environment/stop";
pub const DELIVERIES_MERGE: &str = "/api/deliveries/merge";

pub const HABITS: &str = "/api/habits";
pub const HABIT: &str = "/api/habits/{id}";

pub const EVENTS: &str = "/ws";
pub const TERMINAL: &str = "/ws/terminal/{id}";

/// `route` with each of its `{name}` parts replaced by one of `values`, in order.
pub fn path(route: &str, values: &[&str]) -> String {
    let mut values = values.iter();
    route
        .split('/')
        .map(|part| match values.as_slice().first() {
            Some(value) if part.starts_with('{') => {
                values.next();
                encoded(value).to_string()
            }
            _ => part.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// A name as one part of a path or of a query, whatever the characters it holds.
pub fn encoded(name: &str) -> PercentEncode<'_> {
    const KEPT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
    utf8_percent_encode(name, KEPT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_value_within_its_part_of_the_path() {
        assert_eq!(
            path(REPO_NOTES, &["shop/api {name}"]),
            "/api/repos/shop%2Fapi%20%7Bname%7D/notes"
        );
        assert_eq!(path(REPO, &["../a b?"]), "/api/repos/..%2Fa%20b%3F");
        assert_eq!(path(REPO, &["my-app_1.0"]), "/api/repos/my-app_1.0");
        assert_eq!(path(HEALTH, &[]), HEALTH);
    }
}
