// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The `@` mentions of a message: finding them, suggesting them while they are typed, and inserting them.

use std::ops::Range;
use std::sync::Arc;

use crate::model::{AgentView, ProjectSummary};

const MAX_SUGGESTIONS: usize = 6;

/// What a `@` can name: an agent by its ticket ref, a project by its name.
#[derive(Debug, Clone)]
pub enum MentionTarget {
    Agent(Arc<AgentView>),
    Project(ProjectSummary),
}

impl MentionTarget {
    pub fn name(&self) -> &str {
        match self {
            Self::Agent(agent) => &agent.ticket_ref,
            Self::Project(project) => &project.name,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Mention {
    /// Where it stands in the text, its `@` included.
    pub range: Range<usize>,
    pub target: MentionTarget,
}

/// The mention being typed at the caret: the place of its `@` and what follows it. An `@` counts at
/// the start of the text or after a space, and a space ends it.
pub fn active_query(text: &str, caret: usize) -> Option<(usize, &str)> {
    let before = text.get(..caret)?;
    let start = before.rfind('@')?;
    let query = &before[start + 1..];
    let opens = before[..start].chars().next_back().is_none_or(char::is_whitespace);
    (opens && !query.contains(char::is_whitespace)).then_some((start, query))
}

/// The items whose name contains the query, the names that start with it first.
fn ranked<T>(items: Vec<T>, query: &str, name: impl Fn(&T) -> &str, also: impl Fn(&T) -> &str) -> Vec<T> {
    let needle = query.to_lowercase();
    let mut matches: Vec<_> = items
        .into_iter()
        .filter(|item| name(item).to_lowercase().contains(&needle) || also(item).to_lowercase().contains(&needle))
        .collect();
    matches.sort_by_cached_key(|item| {
        let name = name(item).to_lowercase();
        (!name.starts_with(&needle), name)
    });
    matches.truncate(MAX_SUGGESTIONS);
    matches
}

/// What the query may name: the agents by ticket ref or title, then the projects by name.
pub fn candidates(query: &str, agents: &[Arc<AgentView>], projects: &[ProjectSummary]) -> Vec<MentionTarget> {
    let agents = ranked(agents.to_vec(), query, |agent| &agent.ticket_ref, |agent| &agent.title);
    let projects = ranked(projects.to_vec(), query, |project| &project.name, |_| "");
    agents
        .into_iter()
        .map(MentionTarget::Agent)
        .chain(projects.into_iter().map(MentionTarget::Project))
        .collect()
}

/// Replaces the mention being typed with `@NAME ` and gives the new text and caret.
pub fn insert(text: &str, start: usize, caret: usize, name: &str) -> (String, usize) {
    // Spaces only: a line break after the mention is the master's, and stays.
    let after = text[caret..].trim_start_matches([' ', '\t']);
    let before = format!("{}@{name} ", &text[..start]);
    let caret = before.len();
    (before + after, caret)
}

fn is_token_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-')
}

/// What `name` names in full; where a ticket ref and a project name are the same, the agent wins,
/// and the newest of the agents that share a ref.
fn resolve(name: &str, agents: &[Arc<AgentView>], projects: &[ProjectSummary]) -> Option<MentionTarget> {
    if let Some(agent) = agents
        .iter()
        .rfind(|agent| agent.ticket_ref.to_lowercase() == name.to_lowercase())
    {
        return Some(MentionTarget::Agent(Arc::clone(agent)));
    }
    projects
        .iter()
        .find(|project| project.name == name)
        .or_else(|| {
            projects
                .iter()
                .rfind(|project| project.name.to_lowercase() == name.to_lowercase())
        })
        .map(|project| MentionTarget::Project(project.clone()))
}

/// Reads the mention that starts `rest`, right after its `@`: its length and what it names.
fn read_mention(rest: &str, agents: &[Arc<AgentView>], projects: &[ProjectSummary]) -> Option<(usize, MentionTarget)> {
    // A ref no token can hold (`#42`, `owner/repo#42`) is looked for as it is written, the longest first.
    let mut odd: Vec<_> = agents
        .iter()
        .rev()
        .filter(|agent| !agent.ticket_ref.chars().all(is_token_char))
        .collect();
    odd.sort_by_key(|agent| std::cmp::Reverse(agent.ticket_ref.len()));
    for agent in odd {
        let length = agent.ticket_ref.len();
        let Some((name, after)) = rest.split_at_checked(length) else {
            continue;
        };
        let mut next = after.chars();
        let is_word = |character: char| character.is_ascii_alphanumeric() || character == '_';
        let goes_on = match next.next() {
            Some('.') => next.next().is_some_and(is_word),
            Some(character) => is_word(character) || character == '-',
            None => false,
        };
        if name.to_lowercase() == agent.ticket_ref.to_lowercase() && !goes_on {
            return Some((length, MentionTarget::Agent(Arc::clone(agent))));
        }
    }
    // A token is read whole, dots included, so that `@api` is never found in `@api.v2`; only the
    // punctuation that ends it is given up.
    let mut name = &rest[..rest.find(|character| !is_token_char(character)).unwrap_or(rest.len())];
    while !name.is_empty() {
        if let Some(target) = resolve(name, agents, projects) {
            return Some((name.len(), target));
        }
        name = name.strip_suffix(['.', '-', '_'])?;
    }
    None
}

/// The `@REF` and `@NAME` mentions of known agents and projects, in the order of the text.
pub fn find_mentions(text: &str, agents: &[Arc<AgentView>], projects: &[ProjectSummary]) -> Vec<Mention> {
    let mut mentions: Vec<Mention> = Vec::new();
    for (start, _) in text.match_indices('@') {
        let is_inside = mentions.last().is_some_and(|last| start < last.range.end);
        let opens = text[..start].chars().next_back().is_none_or(char::is_whitespace);
        if is_inside || !opens {
            continue;
        }
        if let Some((length, target)) = read_mention(&text[start + 1..], agents, projects) {
            mentions.push(Mention {
                range: start..start + 1 + length,
                target,
            });
        }
    }
    mentions
}

/// What a message names: the ids of every agent that shares a mentioned ref, and the projects, each once.
pub fn mentioned(text: &str, agents: &[Arc<AgentView>], projects: &[ProjectSummary]) -> (Vec<String>, Vec<String>) {
    let found = find_mentions(text, agents, projects);
    let is_named = |wanted: &dyn Fn(&MentionTarget) -> bool| found.iter().any(|mention| wanted(&mention.target));
    let agent_ids = agents
        .iter()
        .filter(|agent| {
            is_named(&|target| {
                matches!(target, MentionTarget::Agent(named)
                    if named.ticket_ref.to_lowercase() == agent.ticket_ref.to_lowercase())
            })
        })
        .map(|agent| agent.id.clone())
        .collect();
    let names = projects
        .iter()
        .filter(|project| {
            is_named(&|target| matches!(target, MentionTarget::Project(named) if named.name == project.name))
        })
        .map(|project| project.name.clone())
        .collect();
    (agent_ids, names)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::factory::tests::agent;

    fn agents(refs: &[&str]) -> Vec<Arc<AgentView>> {
        refs.iter()
            .enumerate()
            .map(|(index, ticket)| Arc::new(agent(&format!("id{index}"), json!({ "ticketRef": ticket }))))
            .collect()
    }

    fn projects(names: &[&str]) -> Vec<ProjectSummary> {
        names
            .iter()
            .map(|name| ProjectSummary {
                name: (*name).to_owned(),
                path: format!("/projects/{name}"),
            })
            .collect()
    }

    fn found(text: &str, refs: &[&str], names: &[&str]) -> Vec<String> {
        find_mentions(text, &agents(refs), &projects(names))
            .into_iter()
            .map(|mention| text[mention.range].to_owned())
            .collect()
    }

    #[test]
    fn a_query_starts_after_a_space_and_ends_at_one() {
        assert_eq!(active_query("ask @AP", 7), Some((4, "AP")));
        assert_eq!(active_query("@", 1), Some((0, "")));
        assert_eq!(active_query("jane@example", 12), None);
        assert_eq!(active_query("@APP-1 go", 9), None);
    }

    #[test]
    fn a_token_is_read_whole_but_the_punctuation_that_ends_it() {
        assert_eq!(found("see @app-1, then @app-1.", &["APP-1"], &[]), ["@app-1", "@app-1"]);
        assert!(found("see @api.v2", &[], &["api"]).is_empty());
        assert!(found("mail@app-1", &["APP-1"], &[]).is_empty());
    }

    #[test]
    fn finds_a_ref_no_token_can_hold() {
        assert_eq!(
            found("@owner/repo#42: go", &["owner/repo#42", "#4"], &[]),
            ["@owner/repo#42"]
        );
        assert!(found("@#42", &["#4"], &[]).is_empty());
    }

    #[test]
    fn a_shared_ref_names_every_agent_that_has_it() {
        let (ids, names) = mentioned(
            "@APP-1 @shop",
            &agents(&["APP-1", "app-1", "APP-2"]),
            &projects(&["shop"]),
        );
        assert_eq!((ids, names), (vec!["id0".into(), "id1".into()], vec!["shop".into()]));
    }

    #[test]
    fn suggests_first_what_starts_with_the_query() {
        let names: Vec<_> = candidates("ap", &agents(&["MAP-1", "APP-2"]), &projects(&["api", "shop"]))
            .iter()
            .map(|target| target.name().to_owned())
            .collect();
        assert_eq!(names, ["APP-2", "MAP-1", "api"]);
    }

    #[test]
    fn inserting_keeps_the_line_break_after_the_mention() {
        assert_eq!(insert("ask @ap  now", 4, 7, "APP-1"), ("ask @APP-1 now".to_owned(), 11));
        assert_eq!(insert("@ap\nnow", 0, 3, "APP-1"), ("@APP-1 \nnow".to_owned(), 7));
    }

    #[test]
    fn accented_text_around_a_mention_is_no_trouble() {
        assert_eq!(
            found("\u{e9}t\u{e9} @APP-1\u{e9}", &["APP-1", "#\u{e9}42"], &[]),
            ["@APP-1"]
        );
    }
}
